//! WTHR-06's scene: a server under weather and clients that follow it, on one loopback network.
//! It drives the replication cores directly, with a registry that holds the weather alone.

#![allow(dead_code)]

use std::net::SocketAddr;
use std::sync::Arc;

use euc_ecs::{World, WorldDesc};
use euc_gameplay_net::{NetSide, NetWeatherPlugin, WeatherSync};
use euc_replication::{
    replication_channels, ReplicationChannels, ReplicationClient, ReplicationRegistry,
    ReplicationServer,
};
use euc_transport::{
    ChannelLayout, ClientId, ConnectToken, Endpoint, EndpointDesc, JitterModel, Key, LinkModel,
    LoopbackNet, LossModel, NetConditioner, NetInstant, TokenMinter, TokenParams, TransportEvents,
    USER_DATA_BYTES,
};
use euc_weather::{
    install_weather, tick_weather, ClimateProfile, RegionId, SurfaceWetness, WeatherGrid,
    WeatherGridDesc, WetnessModel, WorldClock, DEFAULT_CELL_M,
};

const PROTOCOL: u64 = 0x4555_435f_5754_4852;
const TICK_US: u64 = 16_667;
const START: NetInstant = NetInstant::from_secs(1_000);
const SERVER_PORT: u16 = 40_000;
pub const TICK_S: f64 = 1.0 / 60.0;
pub const DAY_S: f64 = 86_400.0;

fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

fn server_key() -> Key {
    Key::derive("euc weather tests", b"server")
}

pub fn layout() -> ChannelLayout {
    replication_channels(ChannelLayout::builder())
        .build()
        .unwrap()
}

/// A token minted at `now`, so a client can join at any point of a session.
fn token_for(client: u64, now: NetInstant) -> ConnectToken {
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

/// A late, jittery link that loses `loss` of its packets.
pub fn bad_link(seed: u64, loss: f32) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: 60.0,
            jitter: JitterModel::Normal { sigma_ms: 10.0 },
            loss: LossModel::Random { p: loss },
            ..LinkModel::default()
        },
        seed,
    )
}

pub fn grid_of(side: u32, seed: u64) -> WeatherGrid {
    WeatherGrid::new(
        WeatherGridDesc::centred(side, side, DEFAULT_CELL_M, seed),
        ClimateProfile::temperate(),
    )
    .unwrap()
}

/// A world with time and weather, and the plugin for `side`.
pub fn world(
    side: NetSide,
    clock: WorldClock,
    grid: Option<WeatherGrid>,
    hz: u32,
) -> (World, Arc<ReplicationRegistry>) {
    let mut world = World::new(WorldDesc::default());
    let mut builder = ReplicationRegistry::builder();
    NetWeatherPlugin::register_replication(&mut builder).unwrap();
    let registry = Arc::new(builder.finish(&mut world).unwrap());
    if let Some(grid) = grid {
        world.insert_resource(grid);
    }
    world.insert_resource(SurfaceWetness::new(WetnessModel::default()));
    install_weather(&mut world, clock);
    NetWeatherPlugin { side }.install(&mut world, &registry, hz);
    (world, registry)
}

/// One tick of a world with no network: the weather, then its systems.
pub fn tick(world: &mut World) {
    tick_weather(world, TICK_S);
    world.run_schedule();
}

pub fn grid(world: &World) -> &WeatherGrid {
    world.resource().unwrap()
}

pub fn grid_mut(world: &mut World) -> &mut WeatherGrid {
    world.resource_mut().unwrap()
}

pub fn clock(world: &World) -> &WorldClock {
    world.resource().unwrap()
}

pub fn clock_mut(world: &mut World) -> &mut WorldClock {
    world.resource_mut().unwrap()
}

pub fn wetness(world: &World) -> &SurfaceWetness {
    world.resource().unwrap()
}

pub fn sync(world: &World) -> WeatherSync {
    *world.resource().unwrap()
}

/// Whether two worlds have the same weather in every region, both moved on to one time (the
/// clocks may be a little apart): the kind it goes to, the count and the next decision bit for
/// bit, and the look within 1e-5.
pub fn differ(a: &World, b: &World) -> Option<String> {
    let calendar = euc_weather::SeasonCalendar::default();
    let at = clock(a).seconds().max(clock(b).seconds()) + 1.0;
    let moved = |world: &World| {
        let mut grid = grid(world).clone();
        grid.update(&WorldClock::new(at, 1.0), &calendar);
        grid
    };
    let (a, b) = (moved(a), moved(b));
    for id in (0..a.region_count()).map(RegionId) {
        let (x, y) = (a.region_chain(id)?, b.region_chain(id)?);
        if (x.to.kind, x.decisions, x.next_decision_s.to_bits())
            != (y.to.kind, y.decisions, y.next_decision_s.to_bits())
        {
            return Some(format!("{id:?}: {x:?} and {y:?}"));
        }
        let (x, y) = (a.region_state(id)?, b.region_state(id)?);
        let off = [
            x.intensity - y.intensity,
            x.cloud_cover - y.cloud_cover,
            x.precip_mm_per_h - y.precip_mm_per_h,
            x.fog_density - y.fog_density,
            x.temperature_c - y.temperature_c,
            x.humidity - y.humidity,
            x.lightning_per_min - y.lightning_per_min,
        ];
        if x.kind != y.kind || off.iter().any(|v| v.abs() > 1e-5) {
            return Some(format!("{id:?}: {x:?} and {y:?}"));
        }
    }
    None
}

pub struct Client {
    pub world: World,
    endpoint: Endpoint,
    events: TransportEvents,
    core: ReplicationClient,
}

pub struct Session {
    net: LoopbackNet,
    pub world: World,
    endpoint: Endpoint,
    events: TransportEvents,
    pub core: ReplicationServer,
    pub clients: Vec<Client>,
    now: NetInstant,
    pub tick: u64,
}

impl Session {
    pub fn new(clock: WorldClock, grid: Option<WeatherGrid>) -> Self {
        let net = LoopbackNet::new();
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        let endpoint = Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap();
        let (world, registry) = world(NetSide::Server, clock, grid, 1);
        let channels = ReplicationChannels::from_layout(endpoint.layout()).unwrap();
        Self {
            net,
            world,
            endpoint,
            events: TransportEvents::default(),
            core: ReplicationServer::new(registry, channels),
            clients: Vec::new(),
            now: START,
            tick: 0,
        }
    }

    /// Connects a client with `grid`, whose clock stands at the epoch. Its index.
    pub fn join(&mut self, grid: Option<WeatherGrid>, link: Option<NetConditioner>) -> usize {
        let i = self.clients.len();
        let mut desc = EndpointDesc::client(PROTOCOL, layout());
        desc.conditioner = link;
        let mut endpoint = Endpoint::loopback(desc, &self.net, addr(41_000 + i as u16)).unwrap();
        endpoint
            .connect(self.now, token_for(i as u64 + 1, self.now))
            .unwrap();
        let (world, registry) = world(NetSide::Client, WorldClock::default(), grid, 1);
        let channels = ReplicationChannels::from_layout(endpoint.layout()).unwrap();
        self.clients.push(Client {
            world,
            endpoint,
            events: TransportEvents::default(),
            core: ReplicationClient::new(registry, channels),
        });
        i
    }

    /// One tick: clients flush, the server receives, simulates and sends, clients receive and
    /// simulate.
    pub fn step(&mut self) {
        self.now = self.now.add_micros(TICK_US);
        self.tick += 1;
        let now = self.now;
        for c in &mut self.clients {
            c.core.set_tick(self.tick, 60);
            c.core.send(&mut c.endpoint);
            c.endpoint.flush(now).unwrap();
        }
        self.endpoint.poll(now, &mut self.events).unwrap();
        self.core
            .receive(&mut self.world, &mut self.endpoint, &self.events, self.tick)
            .unwrap();
        tick(&mut self.world);
        self.core
            .send(&mut self.world, &mut self.endpoint, self.tick)
            .unwrap();
        self.endpoint.flush(now).unwrap();
        for c in &mut self.clients {
            c.endpoint.poll(now, &mut c.events).unwrap();
            c.core
                .receive(&mut c.world, &mut c.endpoint, &c.events)
                .unwrap();
            tick(&mut c.world);
        }
    }

    pub fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.step();
        }
    }

    /// The server alone, before anybody joins: `ticks` of its world.
    pub fn alone(&mut self, ticks: u64) {
        assert!(self.clients.is_empty());
        for _ in 0..ticks {
            tick(&mut self.world);
        }
    }

    /// Steps until client `i` stands as `want`; panics after `limit` ticks.
    pub fn until(&mut self, i: usize, want: WeatherSync, limit: u64) {
        for _ in 0..limit {
            if sync(&self.clients[i].world) == want {
                return;
            }
            self.step();
        }
        panic!(
            "client {i} is {:?}, not {want:?}",
            sync(&self.clients[i].world)
        );
    }

    /// How client `i`'s weather differs from the server's.
    pub fn off(&self, i: usize) -> Option<String> {
        differ(&self.world, &self.clients[i].world)
    }
}
