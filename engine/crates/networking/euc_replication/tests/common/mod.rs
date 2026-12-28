//! A server and clients on one loopback network, driving the replication cores directly, and
//! the fixtures the oracle tests replicate.

#![allow(dead_code)]

pub mod raw;
pub mod rpcs;

use std::net::SocketAddr;
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{Component, Entity, Resource, World, WorldDesc};
use euc_reflect::Reflect;
use euc_replication::{
    replication_channels, ApplyReport, NetClass, NetClassDesc, NetEntity, NetReplicate, Owner,
    RelevancyMode, Replicated, ReplicationChannels, ReplicationClient, ReplicationConfig,
    ReplicationError, ReplicationRegistry, ReplicationRegistryBuilder, ReplicationServer, SendMode,
    SendReport,
};
use euc_transport::{
    BitWriter, Channel, ChannelLayout, ClientId, ConnectToken, ConnectionId, Endpoint,
    EndpointDesc, Key, LoopbackNet, NetCodec, NetConditioner, NetInstant, TokenMinter, TokenParams,
    TransportEvents, USER_DATA_BYTES,
};

pub const PROTOCOL: u64 = 0x4555_435f_5245_504c;
pub const TICK_US: u64 = 16_667;
pub const START: NetInstant = NetInstant::from_secs(1_000);

// Fixtures: every stream and condition, and quantised floats.

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
pub struct Position {
    #[net(range = -512.0..=512.0, precision = 0.01)]
    pub x: f32,
    #[net(range = -512.0..=512.0, precision = 0.01)]
    pub y: f32,
}
impl Component for Position {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = OwnerOnly)]
pub struct Ammo {
    #[net(range = 0..=999)]
    pub rounds: u16,
}
impl Component for Ammo {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = SkipOwner)]
pub struct Pose {
    #[net(range = -1.0..=1.0, bits = 8)]
    pub lean: f32,
}
impl Component for Pose {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = event, condition = All)]
pub struct Label(pub u32);
impl Component for Label {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = event, condition = OwnerOnly)]
pub struct Secret {
    pub code: u32,
}
impl Component for Secret {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = event, condition = SkipOwner)]
pub struct Emote {
    #[net(range = 0..=15)]
    pub id: u8,
}
impl Component for Emote {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = TeamOnly)]
pub struct Plan(pub u8);
impl Component for Plan {}

macro_rules! bulk {
    ($($name:ident),*) => {$(
        /// 1,024 bits, so a few of them pass one chunk.
        #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq, Default)]
        #[replicated(stream = snapshot)]
        pub struct $name {
            pub a: i64, pub b: i64, pub c: i64, pub d: i64,
            pub e: i64, pub f: i64, pub g: i64, pub h: i64,
            pub i: i64, pub j: i64, pub k: i64, pub l: i64,
            pub m: i64, pub n: i64, pub o: i64, pub p: i64,
        }
        impl Component for $name {}
        impl $name {
            pub fn filled(v: i64) -> Self {
                Self { a: v, b: v, c: v, d: v, e: v, f: v, g: v, h: v,
                       i: v, j: v, k: v, l: v, m: v, n: v, o: v, p: v }
            }
        }
    )*};
}
bulk!(Bulk0, Bulk1, Bulk2, Bulk3, Bulk4, Bulk5, Bulk6, Bulk7, Bulk8, Bulk9);

/// Every fixture and two classes.
/// `Err` naming the first entity in two of a join's states (queued, in flight, spawned,
/// parked), each sorted.
pub fn join_states_disjoint(states: &[Vec<NetEntity>; 4]) -> Result<(), String> {
    const NAMES: [&str; 4] = ["queued", "in flight", "spawned", "parked"];
    for a in 0..4 {
        for b in a + 1..4 {
            if let Some(n) = states[a]
                .iter()
                .find(|n| states[b].binary_search(n).is_ok())
            {
                return Err(format!("{n:?} is both {} and {}", NAMES[a], NAMES[b]));
            }
        }
    }
    Ok(())
}

pub fn builder() -> ReplicationRegistryBuilder {
    let mut b = ReplicationRegistry::builder();
    b.register::<Position>().unwrap();
    b.register::<Ammo>().unwrap();
    b.register::<Pose>().unwrap();
    b.register::<Label>().unwrap();
    b.register::<Secret>().unwrap();
    b.register::<Emote>().unwrap();
    b.register::<Plan>().unwrap();
    b.register::<Bulk0>().unwrap();
    b.register::<Bulk1>().unwrap();
    b.register::<Bulk2>().unwrap();
    b.register::<Bulk3>().unwrap();
    b.register::<Bulk4>().unwrap();
    b.register::<Bulk5>().unwrap();
    b.register::<Bulk6>().unwrap();
    b.register::<Bulk7>().unwrap();
    b.register::<Bulk8>().unwrap();
    b.register::<Bulk9>().unwrap();
    b.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
    b.register_class(NetClassDesc::new("prop", 50.0)).unwrap();
    b
}

/// Inserts `Bulk0` to `Bulk{n-1}`, each filled with `v`.
pub fn insert_bulk(world: &mut World, e: Entity, n: usize, v: i64) {
    macro_rules! each {
        ($($i:literal => $t:ident),*) => {$(
            if $i < n { world.insert(e, $t::filled(v)).unwrap(); }
            else { world.remove::<$t>(e).unwrap(); }
        )*};
    }
    each!(0 => Bulk0, 1 => Bulk1, 2 => Bulk2, 3 => Bulk3, 4 => Bulk4, 5 => Bulk5, 6 => Bulk6,
          7 => Bulk7, 8 => Bulk8, 9 => Bulk9);
}

pub fn layout() -> ChannelLayout {
    replication_channels(ChannelLayout::builder().channel("input", Channel::Unreliable, 10))
        .build()
        .unwrap()
}

pub fn server_key() -> Key {
    Key::derive("euc replication tests", b"server")
}

pub fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

pub const SERVER_PORT: u16 = 40_000;

pub fn token_for(client: u64) -> ConnectToken {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&client.to_le_bytes());
    TokenMinter::new(PROTOCOL, server_key())
        .mint(TokenParams {
            client_id: ClientId(client),
            server_addrs: vec![addr(SERVER_PORT)],
            created: START.as_secs(),
            expires: START.as_secs() + 30,
            timeout_s: 0,
            user_data: [client as u8; USER_DATA_BYTES],
            client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
            nonce,
        })
        .unwrap()
}

pub fn world_with(builder: &ReplicationRegistryBuilder) -> (World, Arc<ReplicationRegistry>) {
    let mut world = World::new(WorldDesc::default());
    let registry = Arc::new(builder.clone().finish(&mut world).unwrap());
    (world, registry)
}

pub struct Server {
    pub world: World,
    pub endpoint: Endpoint,
    pub events: TransportEvents,
    pub core: ReplicationServer,
    pub registry: Arc<ReplicationRegistry>,
}

pub struct Client {
    pub id: u64,
    pub world: World,
    pub endpoint: Endpoint,
    pub events: TransportEvents,
    pub core: ReplicationClient,
    pub registry: Arc<ReplicationRegistry>,
    pub last: Result<ApplyReport, ReplicationError>,
    /// Every replication message received, per step: (channel, payload).
    pub received: Vec<Vec<(u8, Vec<u8>)>>,
}

/// A server and clients, stepped one tick at a time on a simulated clock.
pub struct Session {
    pub net: LoopbackNet,
    pub server: Server,
    pub clients: Vec<Client>,
    pub now: NetInstant,
    pub tick: u64,
    pub last_send: SendReport,
    pub channels: ReplicationChannels,
    pub record: bool,
    /// Runs every world's `Tick` schedule each step: the server's between `receive` and
    /// `send` (with [`SessionTick`] set), each client's after `receive`, so events flip.
    pub simulate: bool,
    /// Every entity [`Session::spawn`] made, so [`Session::check`] can ask each live one of
    /// the client.
    pub spawned: Vec<Entity>,
}

/// The tick being simulated, while [`Session::simulate`] is on.
pub struct SessionTick(pub u64);
impl Resource for SessionTick {}

impl Session {
    pub fn new(clients: usize) -> Self {
        Self::with(clients, |_| None, |_| {})
    }

    pub fn with(
        clients: usize,
        conditioner: impl Fn(usize) -> Option<NetConditioner>,
        tweak_server: impl FnOnce(&mut EndpointDesc),
    ) -> Self {
        Self::build(
            clients,
            conditioner,
            tweak_server,
            WorldDesc::default(),
            &ReplicationConfig::default(),
            &builder(),
        )
    }

    /// A session whose server and clients finish their registries from `builder`.
    pub fn with_builder(
        clients: usize,
        conditioner: impl Fn(usize) -> Option<NetConditioner>,
        builder: &ReplicationRegistryBuilder,
    ) -> Self {
        Self::build(
            clients,
            conditioner,
            |_| {},
            WorldDesc::default(),
            &ReplicationConfig::default(),
            builder,
        )
    }

    /// A session whose registries come from `builder` and whose server endpoint `tweak_server`
    /// adjusts.
    pub fn with_builder_tweaked(
        clients: usize,
        conditioner: impl Fn(usize) -> Option<NetConditioner>,
        tweak_server: impl FnOnce(&mut EndpointDesc),
        builder: &ReplicationRegistryBuilder,
    ) -> Self {
        Self::build(
            clients,
            conditioner,
            tweak_server,
            WorldDesc::default(),
            &ReplicationConfig::default(),
            builder,
        )
    }

    /// A session whose server world and replication config are given.
    pub fn configured(
        clients: usize,
        conditioner: impl Fn(usize) -> Option<NetConditioner>,
        world: WorldDesc,
        config: &ReplicationConfig,
    ) -> Self {
        Self::build(clients, conditioner, |_| {}, world, config, &builder())
    }

    /// A session with both the registrations and the replication config given.
    pub fn configured_with(
        clients: usize,
        conditioner: impl Fn(usize) -> Option<NetConditioner>,
        config: &ReplicationConfig,
        builder: &ReplicationRegistryBuilder,
    ) -> Self {
        Self::build(
            clients,
            conditioner,
            |_| {},
            WorldDesc::default(),
            config,
            builder,
        )
    }

    fn build(
        clients: usize,
        conditioner: impl Fn(usize) -> Option<NetConditioner>,
        tweak_server: impl FnOnce(&mut EndpointDesc),
        world_desc: WorldDesc,
        config: &ReplicationConfig,
        registrations: &ReplicationRegistryBuilder,
    ) -> Self {
        let net = LoopbackNet::new();
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        desc.server_info = 60;
        tweak_server(&mut desc);
        let endpoint = Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap();
        let mut world = World::new(world_desc);
        let registry = Arc::new(registrations.clone().finish(&mut world).unwrap());
        let channels = ReplicationChannels::from_layout(endpoint.layout()).unwrap();
        let mut core = ReplicationServer::with_config(Arc::clone(&registry), channels, config);
        // Every test but `tests/relevancy.rs` sends every entity to every client (REPL-06).
        core.set_relevancy_mode(RelevancyMode::Everyone);
        let mut session = Self {
            net,
            server: Server {
                world,
                endpoint,
                events: TransportEvents::default(),
                core,
                registry,
            },
            clients: Vec::new(),
            now: START,
            tick: 0,
            last_send: SendReport::default(),
            channels,
            record: false,
            simulate: false,
            spawned: Vec::new(),
        };
        for i in 0..clients {
            session.add_client_with(conditioner(i), registrations);
        }
        session
    }

    /// Adds a client with its own world and a registry finished from `builder`; returns its
    /// index.
    pub fn add_client_with(
        &mut self,
        conditioner: Option<NetConditioner>,
        builder: &ReplicationRegistryBuilder,
    ) -> usize {
        let i = self.clients.len();
        let id = i as u64 + 1;
        let mut desc = EndpointDesc::client(PROTOCOL, layout());
        desc.conditioner = conditioner;
        let mut endpoint = Endpoint::loopback(desc, &self.net, addr(41_000 + i as u16)).unwrap();
        endpoint.connect(self.now, token_for(id)).unwrap();
        let (world, registry) = world_with(builder);
        let channels = ReplicationChannels::from_layout(endpoint.layout()).unwrap();
        let core = ReplicationClient::new(Arc::clone(&registry), channels);
        self.clients.push(Client {
            id,
            world,
            endpoint,
            events: TransportEvents::default(),
            core,
            registry,
            last: Ok(ApplyReport::default()),
            received: Vec::new(),
        });
        i
    }

    /// Picks the server's send mode; call before the first step.
    pub fn set_mode(&mut self, mode: SendMode) {
        self.server.core.set_mode(mode);
    }

    pub fn add_client(&mut self) -> usize {
        self.add_client_with(None, &builder())
    }

    /// One tick: clients write their RPCs and flush; the server polls, receives, sends and
    /// flushes; clients poll and receive.
    pub fn step(&mut self) {
        self.now = self.now.add_micros(TICK_US);
        self.tick += 1;
        let now = self.now;
        for c in &mut self.clients {
            c.core.set_tick(self.tick, 60);
            c.core.send(&mut c.endpoint);
            c.endpoint.flush(now).unwrap();
        }
        let s = &mut self.server;
        s.endpoint.poll(now, &mut s.events).unwrap();
        s.core
            .receive(&mut s.world, &mut s.endpoint, &s.events, self.tick)
            .unwrap();
        if self.simulate {
            s.world.insert_resource(SessionTick(self.tick));
            s.world.run_schedule();
        }
        // TRAN-31 review F1: no connection is sent a snapshot or a join batch while the
        // server's `Hello` to it is unacked. The gate's state as `send` reads it, and what each
        // such connection's snapshot and blob channels had queued before it.
        let (snapshot, blob) = (
            self.channels.snapshot.0 as usize,
            self.channels.blob.0 as usize,
        );
        let gated: Vec<(ConnectionId, u64, u64)> = s
            .core
            .clients()
            .filter(|conn| s.core.hello_acked(*conn) == Some(false))
            .filter_map(|conn| {
                let per = &s.endpoint.connection(conn)?.stats().per_channel;
                Some((conn, per[snapshot].messages_sent, per[blob].messages_sent))
            })
            .collect();
        self.last_send = s
            .core
            .send(&mut s.world, &mut s.endpoint, self.tick)
            .unwrap();
        for (conn, snapshots, batches) in gated {
            let Some(c) = s.endpoint.connection(conn) else {
                continue;
            };
            let per = &c.stats().per_channel;
            assert_eq!(
                (per[snapshot].messages_sent, per[blob].messages_sent),
                (snapshots, batches),
                "tick {}, {conn:?}: a snapshot or join batch before the `Hello` was acked",
                self.tick
            );
        }
        // REPL-10 review F2: at every send, each client's entities are in one state at most.
        let conns: Vec<ConnectionId> = s.core.clients().collect();
        for conn in conns {
            if let Err(e) = join_states_disjoint(&s.core.join_states(conn)) {
                panic!("tick {}, {conn:?}: {e}", self.tick);
            }
        }
        s.endpoint.flush(now).unwrap();
        for c in &mut self.clients {
            c.endpoint.poll(now, &mut c.events).unwrap();
            if self.record {
                c.received.push(
                    c.events
                        .messages
                        .iter()
                        .filter(|m| m.channel != self.channels.rpc_unreliable)
                        .map(|m| (m.channel.0, m.payload.clone()))
                        .collect(),
                );
            }
            c.last = c.core.receive(&mut c.world, &mut c.endpoint, &c.events);
            if self.simulate {
                c.world.run_schedule();
            }
        }
    }

    pub fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.step();
        }
    }

    /// Steps until every client's `Hello` has passed both ways.
    pub fn connect_all(&mut self) {
        assert!(self.try_connect_all(), "clients did not connect");
    }

    /// [`Self::connect_all`] that answers whether every client connected within 200 ticks
    /// instead of panicking, for a harness that counts a session that did not (REPL-46).
    pub fn try_connect_all(&mut self) -> bool {
        for _ in 0..200 {
            if self.clients.iter().all(|c| c.core.server_tick().is_some())
                && self.server.core.clients().count() == self.clients.len()
            {
                return true;
            }
            self.step();
        }
        false
    }

    /// Client `i`'s connection on the server.
    pub fn server_conn(&self, i: usize) -> Option<ConnectionId> {
        let id = ClientId(self.clients[i].id);
        self.server
            .endpoint
            .connections()
            .find(|c| c.client_id() == id && c.is_connected())
            .map(|c| c.id())
    }

    /// `Ok` when client `i` holds exactly what the server's view of it says.
    pub fn check(&self, i: usize) -> Result<(), String> {
        let conn = self.server_conn(i).ok_or("not connected")?;
        let view = self
            .server
            .core
            .view(&self.server.world, conn)
            .ok_or("no view")?;
        let state = self.clients[i].core.state(&self.clients[i].world);
        if view == state {
            Ok(())
        } else {
            Err(format!(
                "client {i} at tick {}: first difference {:?} (server {} entities, client {})",
                self.tick,
                view.first_difference(&state),
                view.len(),
                state.len()
            ))
        }
    }

    pub fn check_all(&self) -> Result<(), String> {
        (0..self.clients.len()).try_for_each(|i| self.check(i))
    }

    /// [`Session::check_all`], and every live entity [`Session::spawn`] made that the server
    /// replicates has a proxy on every client. `check` alone compares a client with the
    /// server's view of it, which a send that never happened leaves agreeing; call this once
    /// a test has let the link settle.
    pub fn check_complete(&self) -> Result<(), String> {
        self.check_all()?;
        let world = &self.server.world;
        for i in 0..self.clients.len() {
            for &e in &self.spawned {
                if !world.is_alive(e) || world.get::<NetReplicate>(e).is_none() {
                    continue;
                }
                let Some(net) = self.server.core.net_entity(e) else {
                    continue;
                };
                if self.clients[i].core.map().entity(net).is_none() {
                    return Err(format!(
                        "client {i} at tick {}: no proxy for {net:?}",
                        self.tick
                    ));
                }
            }
        }
        Ok(())
    }

    /// Spawns a replicated server entity of class `pawn`.
    pub fn spawn(&mut self) -> Entity {
        let w = &mut self.server.world;
        let e = w.spawn();
        let class = self.server.registry.class("pawn").unwrap();
        w.insert(
            e,
            NetReplicate {
                class,
                template: None,
            },
        )
        .unwrap();
        self.spawned.push(e);
        e
    }

    pub fn class(&self, name: &str) -> NetClass {
        self.server.registry.class(name).unwrap()
    }

    pub fn own(&mut self, e: Entity, client: usize) {
        let conn = self.server_conn(client).unwrap();
        self.server.world.insert(e, Owner(conn)).unwrap();
    }

    /// Client `i`'s proxy for server entity `e`.
    pub fn proxy(&self, i: usize, e: Entity) -> Option<Entity> {
        let net = self.server.core.net_entity(e)?;
        self.clients[i].core.map().entity(net)
    }

    pub fn template(v: u128) -> Option<AssetId> {
        Some(AssetId(v))
    }
}

/// xorshift64*: deterministic, no dependency.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    pub fn unit(&mut self) -> f32 {
        (self.below(2001) as f32 - 1000.0) / 1000.0
    }
}

/// Bytes of a replication message, written field by field (for hand-made messages).
pub fn message(write: impl FnOnce(&mut BitWriter<'_>)) -> Vec<u8> {
    let mut buf = vec![0u8; 4096];
    let mut w = BitWriter::new(&mut buf);
    write(&mut w);
    let n = w.finish();
    buf.truncate(n);
    buf
}

/// The `Hello` both ends send, with fields given.
pub fn hello(version: u16, schema: u64, classes: u64, tick_rate: u16, server_tick: u64) -> Vec<u8> {
    hello_ring(version, schema, classes, tick_rate, server_tick, 128)
}

/// A `Hello` with `ring_ticks`.
pub fn hello_ring(
    version: u16,
    schema: u64,
    classes: u64,
    tick_rate: u16,
    server_tick: u64,
    ring_ticks: u16,
) -> Vec<u8> {
    let mut out = vec![0u8];
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&schema.to_le_bytes());
    out.extend_from_slice(&classes.to_le_bytes());
    out.extend_from_slice(&tick_rate.to_le_bytes());
    out.extend_from_slice(&server_tick.to_le_bytes());
    out.extend_from_slice(&ring_ticks.to_le_bytes());
    // No settings.
    out.push(0);
    out
}

/// Encodes `value` for a hand-made message.
pub fn encode<T: NetCodec>(w: &mut BitWriter<'_>, value: &T) {
    value.encode(w).unwrap();
}
