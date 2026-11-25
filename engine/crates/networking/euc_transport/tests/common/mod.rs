#![allow(dead_code)]

use std::net::SocketAddr;

use euc_transport::*;

pub mod alone;
pub mod mem;

pub const PROTOCOL: u64 = 0x4555_435f_5445_5354;

pub fn layout() -> ChannelLayout {
    ChannelLayout::builder()
        .channel("input", Channel::Unreliable, 10)
        .channel("snapshot", Channel::Sequenced, 8)
        .channel("events", Channel::Reliable { ordered: true }, 6)
        .channel("blobs", Channel::Reliable { ordered: false }, 4)
        .build()
        .unwrap()
}

pub fn server_key() -> Key {
    Key::derive("euc transport tests", b"server")
}

pub fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

pub fn token_for(client: u64, server: SocketAddr, created: u64, lifetime: u64) -> ConnectToken {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&client.to_le_bytes());
    nonce[8..16].copy_from_slice(&created.to_le_bytes());
    TokenMinter::new(PROTOCOL, server_key())
        .mint(TokenParams {
            client_id: ClientId(client),
            server_addrs: vec![server],
            created,
            expires: created + lifetime,
            timeout_s: 0,
            user_data: [client as u8; USER_DATA_BYTES],
            client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
            nonce,
        })
        .unwrap()
}

/// A server and clients on one loopback network, stepped on a shared simulated clock.
pub struct World {
    pub net: LoopbackNet,
    pub server: Endpoint,
    pub clients: Vec<Endpoint>,
    pub ids: Vec<ConnectionId>,
    pub now: NetInstant,
    pub server_events: Vec<TransportEvents>,
    pub client_events: Vec<Vec<TransportEvents>>,
}

pub const START: NetInstant = NetInstant::from_secs(1_000);

impl World {
    pub fn new(clients: usize, conditioner: Option<NetConditioner>) -> Self {
        Self::with(clients, |_| conditioner.clone(), |_| {})
    }

    pub fn with(
        clients: usize,
        conditioner: impl Fn(usize) -> Option<NetConditioner>,
        tweak_server: impl FnOnce(&mut EndpointDesc),
    ) -> Self {
        Self::with_clients(clients, conditioner, tweak_server, |_| {})
    }

    /// [`World::with`], and `tweak_client` applied to every client's description.
    pub fn with_clients(
        clients: usize,
        conditioner: impl Fn(usize) -> Option<NetConditioner>,
        tweak_server: impl FnOnce(&mut EndpointDesc),
        tweak_client: impl Fn(&mut EndpointDesc),
    ) -> Self {
        let net = LoopbackNet::new();
        let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        sdesc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        sdesc.server_info = 60;
        tweak_server(&mut sdesc);
        let server = Endpoint::loopback(sdesc, &net, addr(40_000)).unwrap();
        let mut world = Self {
            net,
            server,
            clients: Vec::new(),
            ids: Vec::new(),
            now: START,
            server_events: Vec::new(),
            client_events: Vec::new(),
        };
        for i in 0..clients {
            let mut desc = EndpointDesc::client(PROTOCOL, layout());
            desc.conditioner = conditioner(i);
            tweak_client(&mut desc);
            let mut client = Endpoint::loopback(desc, &world.net, addr(41_000 + i as u16)).unwrap();
            let id = client
                .connect(
                    world.now,
                    token_for(i as u64 + 1, addr(40_000), START.as_secs(), 30),
                )
                .unwrap();
            world.clients.push(client);
            world.ids.push(id);
            world.client_events.push(Vec::new());
        }
        world
    }

    /// Advances `ms` milliseconds, one step per `step_ms`: clients flush, the server polls and
    /// flushes, clients poll. Events are kept.
    pub fn run(&mut self, ms: u64, step_ms: u64) {
        let steps = ms / step_ms;
        for _ in 0..steps {
            self.now = self.now.add_millis(step_ms);
            self.step();
        }
    }

    pub fn step(&mut self) {
        let now = self.now;
        for c in &mut self.clients {
            c.flush(now).unwrap();
        }
        let mut ev = TransportEvents::default();
        self.server.poll(now, &mut ev).unwrap();
        self.server_events.push(ev);
        self.server.flush(now).unwrap();
        for (i, c) in self.clients.iter_mut().enumerate() {
            let mut ev = TransportEvents::default();
            c.poll(now, &mut ev).unwrap();
            self.client_events[i].push(ev);
        }
    }

    pub fn client_conn(&mut self, i: usize) -> &mut Connection {
        let id = self.ids[i];
        self.clients[i].connection_mut(id).unwrap()
    }

    pub fn server_conn_of(&mut self, client_id: u64) -> &mut Connection {
        let id = self
            .server
            .connections()
            .find(|c| c.client_id() == ClientId(client_id))
            .map(|c| c.id())
            .unwrap();
        self.server.connection_mut(id).unwrap()
    }

    pub fn server_messages(&self, channel: ChannelId) -> Vec<Vec<u8>> {
        self.server_events
            .iter()
            .flat_map(|e| e.messages.iter())
            .filter(|m| m.channel == channel)
            .map(|m| m.payload.clone())
            .collect()
    }

    pub fn client_messages(&self, i: usize, channel: ChannelId) -> Vec<Vec<u8>> {
        self.client_events[i]
            .iter()
            .flat_map(|e| e.messages.iter())
            .filter(|m| m.channel == channel)
            .map(|m| m.payload.clone())
            .collect()
    }

    pub fn all_connected(&self) -> bool {
        self.clients
            .iter()
            .zip(&self.ids)
            .all(|(c, id)| c.connection(*id).is_some_and(|c| c.is_connected()))
    }
}

pub fn lossy(loss: f32, latency_ms: f32, reorder: f32, seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms,
            jitter: JitterModel::Normal { sigma_ms: 4.0 },
            loss: LossModel::Random { p: loss },
            reorder_p: reorder,
            ..LinkModel::default()
        },
        seed,
    )
}
