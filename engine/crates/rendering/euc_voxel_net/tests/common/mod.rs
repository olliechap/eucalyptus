//! A replication server running the voxel server and clients following it, on one loopback
//! network, driving the replication cores directly in spatial relevancy (VOX-08d).

#![allow(dead_code)]

pub mod fixture;

use std::net::SocketAddr;
use std::sync::Arc;

use euc_ecs::World;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_replication::{
    replication_channels, ApplyReport, NetOrigin, NetReplicate, RelevancyMode, ReplicationChannels,
    ReplicationClient, ReplicationConfig, ReplicationError, ReplicationRegistry,
    ReplicationRegistryBuilder, ReplicationServer, RpcRejected, RpcRejections, ViewPoint,
};
use euc_transport::{
    BitWriter, ChannelLayout, ClientId, ConnectToken, ConnectionId, Endpoint, EndpointDesc, Key,
    LoopbackNet, NetConditioner, NetInstant, TokenMinter, TokenParams, TransportEvents,
    USER_DATA_BYTES,
};
use euc_voxel_data::{VoxelChunks, VoxelEdit};
use euc_voxel_net::{
    flush_voxel_server, follow_state, install_voxel_follow, request_edits, send_voxel_resyncs,
    VoxelFollow, VoxelFollowState, VoxelNetDesc, VoxelNetError, VoxelNetFields, VoxelNetParams,
    VoxelNetServer,
};

pub use fixture::*;

pub const PROTOCOL: u64 = 0x4555_435f_564f_5845;
pub const TICK_US: u64 = 16_667;
pub const START: NetInstant = NetInstant::from_secs(1_000);
pub const SERVER_PORT: u16 = 40_000;
pub const HZ: u16 = 60;

pub fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

fn server_key() -> Key {
    Key::derive("euc voxel net tests", b"server")
}

pub fn layout() -> ChannelLayout {
    replication_channels(ChannelLayout::builder())
        .build()
        .unwrap()
}

/// A token minted at `now`, so a client can join at any point of a session.
pub fn token_for(client: u64, now: NetInstant) -> ConnectToken {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&client.to_le_bytes());
    TokenMinter::new(PROTOCOL, server_key())
        .mint(TokenParams {
            client_id: ClientId(client),
            server_addrs: vec![addr(SERVER_PORT)],
            created: now.as_secs(),
            expires: now.as_secs() + 30,
            timeout_s: 0,
            user_data: [client as u8; USER_DATA_BYTES],
            client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
            nonce,
        })
        .unwrap()
}

/// A view at pixel `(x, y)` of the fixture field (1 m a pixel, at the origin).
pub fn view_at(x: f64, y: f64) -> ViewPoint {
    ViewPoint {
        position: WorldPos(DVec3::new(x, 0.0, y)),
        direction: Vec3::ZERO,
    }
}

/// A view at the field's centre, which reaches all six regions.
pub fn centre() -> ViewPoint {
    view_at(48.0, 32.0)
}

/// A view far from the field, which reaches none of it.
pub fn far() -> ViewPoint {
    view_at(5_000.0, 5_000.0)
}

pub struct Server {
    pub world: World,
    pub endpoint: Endpoint,
    pub events: TransportEvents,
    pub core: ReplicationServer,
    pub registry: Arc<ReplicationRegistry>,
    /// A moving pawn at the field's centre, so the snapshot stream runs as in a game and a
    /// client hears the server's tick.
    pub mover: euc_ecs::Entity,
}

impl Server {
    pub fn voxel(&self) -> &VoxelNetServer {
        self.world.resource::<VoxelNetServer>().unwrap()
    }

    pub fn voxel_mut(&mut self) -> &mut VoxelNetServer {
        self.world.resource_mut::<VoxelNetServer>().unwrap()
    }

    pub fn chunks(&self) -> &VoxelChunks {
        self.world
            .resource::<VoxelNetFields>()
            .unwrap()
            .chunks(ID)
            .unwrap()
    }

    /// The validator refusals replication recorded in the last receive.
    pub fn rejections(&self) -> Vec<RpcRejected> {
        self.world
            .resource::<RpcRejections>()
            .map(|r| r.rejected().to_vec())
            .unwrap_or_default()
    }
}

pub struct Client {
    pub id: u64,
    pub world: World,
    pub endpoint: Endpoint,
    pub events: TransportEvents,
    pub core: ReplicationClient,
    pub registry: Arc<ReplicationRegistry>,
    pub last: Result<ApplyReport, ReplicationError>,
    pub view: Option<ViewPoint>,
    /// A paused client neither sends, acks nor receives: the server's reliable stream to it
    /// stalls and its RPC queue fills.
    pub paused: bool,
}

impl Client {
    pub fn chunks(&self) -> &VoxelChunks {
        self.world
            .resource::<VoxelNetFields>()
            .unwrap()
            .chunks(ID)
            .unwrap()
    }

    pub fn follow(&self) -> &VoxelFollow {
        self.world.resource::<VoxelFollow>().unwrap()
    }

    pub fn state(&self, region: [u16; 2]) -> Result<VoxelFollowState, VoxelNetError> {
        follow_state(&self.world, ID, region)
    }

    pub fn synced(&self, region: [u16; 2]) -> bool {
        matches!(self.state(region), Ok(VoxelFollowState::Synced { .. }))
    }

    /// Every region of the field, row-major.
    pub fn regions(&self) -> Vec<[u16; 2]> {
        let geom = *self
            .world
            .resource::<VoxelNetFields>()
            .unwrap()
            .geometry(ID)
            .unwrap();
        (0..geom.region_count()).map(|i| geom.coord(i)).collect()
    }

    pub fn all_synced(&self) -> bool {
        self.regions().into_iter().all(|r| self.synced(r))
    }

    pub fn request(&mut self, edits: &[VoxelEdit]) -> Result<(), VoxelNetError> {
        request_edits(&mut self.core, &mut self.world, ID, edits)
    }
}

/// How a session is built.
#[derive(Clone)]
pub struct Setup {
    pub desc: VoxelNetDesc,
    pub params: VoxelNetParams,
    pub config: ReplicationConfig,
    pub builder: ReplicationRegistryBuilder,
    pub chunks: fn() -> VoxelChunks,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            desc: desc(),
            params: VoxelNetParams::default(),
            config: ReplicationConfig::default(),
            builder: builder(),
            chunks,
        }
    }
}

/// A voxel server and clients, stepped one tick at a time on a simulated clock.
pub struct Session {
    pub net: LoopbackNet,
    pub server: Server,
    pub clients: Vec<Client>,
    pub now: NetInstant,
    pub tick: u64,
    pub setup: Setup,
    /// Runs the voxel flush before each send.
    pub flush: bool,
    /// Runs the server world's schedule (the drain) each step.
    pub schedule: bool,
    /// Sends each client's flagged resyncs before its send.
    pub resyncs: bool,
    /// The server drops this many received `VoxelResync`s before its drain, as replication
    /// would refuse them as `RateLimited` (#878 review C3).
    pub drop_resyncs: u32,
    pub channels: ReplicationChannels,
}

impl Session {
    pub fn new(clients: usize) -> Self {
        Self::with(clients, Setup::default())
    }

    pub fn with(clients: usize, setup: Setup) -> Self {
        let net = LoopbackNet::new();
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        desc.config.max_connections = desc.config.max_connections.max(70);
        let endpoint = Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap();
        let (mut world, registry) = world_with(&setup.builder);
        let channels = ReplicationChannels::from_layout(endpoint.layout()).unwrap();
        let mut core =
            ReplicationServer::with_config(Arc::clone(&registry), channels, &setup.config);
        core.set_relevancy_mode(RelevancyMode::Spatial);
        VoxelNetServer::install(
            &mut world,
            &registry,
            setup.desc,
            setup.params,
            u32::from(setup.config.budget_kbps_avg),
            HZ,
        )
        .unwrap();
        VoxelNetServer::add_field(&mut world, net_field(), (setup.chunks)()).unwrap();
        let mover = world.spawn();
        let pawn = registry.class("pawn").unwrap();
        world
            .insert(
                mover,
                NetReplicate {
                    class: pawn,
                    template: None,
                },
            )
            .unwrap();
        world.insert(mover, NetOrigin(centre().position)).unwrap();
        world.insert(mover, Mover { x: 0 }).unwrap();
        let mut session = Self {
            net,
            server: Server {
                world,
                endpoint,
                events: TransportEvents::default(),
                core,
                registry,
                mover,
            },
            clients: Vec::new(),
            now: START,
            tick: 0,
            setup,
            flush: true,
            schedule: true,
            resyncs: true,
            drop_resyncs: 0,
            channels,
        };
        for _ in 0..clients {
            session.join();
        }
        session
    }

    /// Adds an honest client viewing the field's centre; returns its index.
    pub fn join(&mut self) -> usize {
        let builder = self.setup.builder.clone();
        let desc = self.setup.desc;
        let chunks = (self.setup.chunks)();
        self.join_with(&builder, desc, chunks, None)
    }

    /// Adds a client with its own registry, follow description and chunks.
    pub fn join_with(
        &mut self,
        builder: &ReplicationRegistryBuilder,
        desc: VoxelNetDesc,
        chunks: VoxelChunks,
        link: Option<NetConditioner>,
    ) -> usize {
        let i = self.clients.len();
        let id = i as u64 + 1;
        let mut ed = EndpointDesc::client(PROTOCOL, layout());
        ed.conditioner = link;
        let mut endpoint = Endpoint::loopback(ed, &self.net, addr(41_000 + i as u16)).unwrap();
        endpoint.connect(self.now, token_for(id, self.now)).unwrap();
        let (mut world, registry) = world_with(builder);
        let mut fields = VoxelNetFields::new();
        fields.insert(&desc, net_field(), chunks).unwrap();
        world.insert_resource(fields);
        install_voxel_follow(&mut world, desc);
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
            view: Some(centre()),
            paused: false,
        });
        i
    }

    /// Client `i`'s connection on the server.
    pub fn conn(&self, i: usize) -> Option<ConnectionId> {
        let id = ClientId(self.clients[i].id);
        self.server
            .endpoint
            .connections()
            .find(|c| c.client_id() == id && c.is_connected())
            .map(|c| c.id())
    }

    /// One tick: clients send and flush; the server polls, receives, sets each client's view,
    /// runs its schedule (stage 2), flushes the voxel server (stage 3), sends and flushes;
    /// clients poll, receive and run their schedules (the follow).
    pub fn step(&mut self) {
        self.step_with(|_, _| {});
    }

    /// [`Session::step`], calling `before_flush` with the server's core and world just before
    /// the voxel flush, where the sync pass reads what multicast reaches.
    pub fn step_with(&mut self, mut before_flush: impl FnMut(&ReplicationServer, &mut World)) {
        self.now = self.now.add_micros(TICK_US);
        self.tick += 1;
        let now = self.now;
        for c in self.clients.iter_mut().filter(|c| !c.paused) {
            c.core.set_tick(self.tick, HZ);
            if self.resyncs {
                send_voxel_resyncs(&mut c.core, &mut c.world);
            }
            c.core.send(&mut c.endpoint);
            let _ = c.endpoint.flush(now);
        }
        let views: Vec<(Option<ConnectionId>, Option<ViewPoint>)> = (0..self.clients.len())
            .map(|i| (self.conn(i), self.clients[i].view))
            .collect();
        let s = &mut self.server;
        s.endpoint.poll(now, &mut s.events).unwrap();
        s.core
            .receive(&mut s.world, &mut s.endpoint, &s.events, self.tick)
            .unwrap();
        for (conn, view) in views {
            if let Some(conn) = conn {
                s.core.set_view(conn, view);
            }
        }
        if self.drop_resyncs > 0
            && let Some(inbox) = s
                .world
                .resource_mut::<euc_replication::RpcInbox<euc_voxel_net::VoxelResync>>()
        {
            let n = inbox.drain().count() as u32;
            self.drop_resyncs = self.drop_resyncs.saturating_sub(n);
        }
        let _ = s.world.insert(
            s.mover,
            Mover {
                x: self.tick as u32,
            },
        );
        if self.schedule {
            s.world.run_schedule();
        }
        before_flush(&s.core, &mut s.world);
        if self.flush {
            flush_voxel_server(&mut s.core, &mut s.world, self.tick);
        }
        s.core
            .send(&mut s.world, &mut s.endpoint, self.tick)
            .unwrap();
        s.endpoint.flush(now).unwrap();
        for c in self.clients.iter_mut().filter(|c| !c.paused) {
            let _ = c.endpoint.poll(now, &mut c.events);
            c.last = c.core.receive(&mut c.world, &mut c.endpoint, &c.events);
            c.world.run_schedule();
        }
    }

    pub fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.step();
        }
    }

    /// Steps until every client's `Hello` has passed both ways.
    pub fn connect_all(&mut self) {
        for _ in 0..200 {
            if self.clients.iter().all(|c| c.core.server_tick().is_some())
                && self.server.core.clients().count() == self.clients.len()
            {
                return;
            }
            self.step();
        }
        panic!("clients did not connect");
    }

    /// Steps until every client follows every region it views, at most `ticks`.
    pub fn sync_all(&mut self, ticks: u64) {
        self.connect_all();
        for _ in 0..ticks {
            if self.clients.iter().all(Client::all_synced) && self.server_synced_all() {
                return;
            }
            self.step();
        }
        panic!("clients did not sync every region");
    }

    /// Whether the server holds every region synced for every client.
    pub fn server_synced_all(&self) -> bool {
        (0..self.clients.len()).all(|i| {
            self.conn(i).is_some_and(|conn| {
                self.clients[i]
                    .regions()
                    .into_iter()
                    .all(|r| self.server.voxel().is_synced(conn, ID, r))
            })
        })
    }

    /// [`Session::sync_all`], except that client `late` does not follow `region`.
    pub fn sync_all_but(&mut self, late: usize, region: [u16; 2]) {
        self.connect_all();
        for _ in 0..300 {
            let done = self.clients.iter().enumerate().all(|(i, c)| {
                c.regions()
                    .into_iter()
                    .all(|r| c.synced(r) || (i == late && r == region))
            });
            if done {
                self.run(10);
                return;
            }
            self.step();
        }
        panic!("clients did not sync");
    }

    /// Steps until nothing waits on the server and every client has heard the last tick.
    pub fn settle(&mut self) {
        for _ in 0..600 {
            self.step();
            if self.server.voxel().waiting_batches() == 0 {
                self.run(30);
                return;
            }
        }
        panic!("the server's batches did not drain");
    }

    /// Client `i` closes its connection, the server sees it go, and the client connects again
    /// as a new client id, keeping its world and follow.
    pub fn reconnect(&mut self, i: usize) {
        let c = &mut self.clients[i];
        let id = c.endpoint.connections().next().unwrap().id();
        c.endpoint
            .disconnect(id, euc_transport::DisconnectReason::Closed);
        self.run(10);
        let c = &mut self.clients[i];
        c.id += 100;
        c.endpoint
            .connect(self.now, token_for(c.id, self.now))
            .unwrap();
    }

    /// Sends a request from client `i` and steps once.
    pub fn send(&mut self, i: usize, edits: &[VoxelEdit]) -> Result<(), VoxelNetError> {
        self.clients[i].request(edits)?;
        self.step();
        Ok(())
    }
}

/// Writes `bytes` on client `i`'s connection, on replication's reliable channel, as a client
/// that skips its own checks would.
pub fn raw_send(s: &mut Session, i: usize, bytes: &[u8]) {
    let channel = s.channels.events;
    let conn = s.clients[i].endpoint.connections_mut().next().unwrap();
    conn.send(channel, bytes).unwrap();
}

/// A client's RPC message: the kind (8), the tick, the RPC's id, then `payload`.
pub fn rpc_message(tick: u64, id: u16, payload: impl FnOnce(&mut BitWriter<'_>)) -> Vec<u8> {
    message(|w| {
        w.write_bits(8, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_bits(u64::from(id), 16).unwrap();
        payload(w);
    })
}

/// A finished world from `builder`.
pub fn registry_world(builder: &ReplicationRegistryBuilder) -> (World, Arc<ReplicationRegistry>) {
    world_with(builder)
}

/// Bytes written field by field, for a hand-made message.
pub fn message(write: impl FnOnce(&mut BitWriter<'_>)) -> Vec<u8> {
    let mut buf = vec![0u8; 4096];
    let mut w = BitWriter::new(&mut buf);
    write(&mut w);
    let n = w.finish();
    buf.truncate(n);
    buf
}

/// A pixel set edit.
pub fn set(x: u32, y: u32, h: u16) -> VoxelEdit {
    VoxelEdit::set(x, y, Some(h))
}

/// Field-wide equality of heights and texels.
pub fn same_field(a: &VoxelChunks, b: &VoxelChunks) -> bool {
    a.field() == b.field()
        && (0..FIELD[1]).all(|y| (0..FIELD[0]).all(|x| a.texel(x, y) == b.texel(x, y)))
}
