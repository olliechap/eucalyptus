//! A server with a relay and clients with voice, on one loopback network and one clock.
#![allow(dead_code)]

use std::net::SocketAddr;

use euc_transport::{
    ChannelLayout, ClientId, ConnectToken, ConnectionId, Endpoint, EndpointDesc, Key, LoopbackNet,
    NetConditioner, NetInstant, TokenMinter, TokenParams, TransportEvents, USER_DATA_BYTES,
};
use euc_voice::{
    voice_channels, SpeakerId, VoiceChannels, VoiceClient, VoiceRelay, VoiceRelayConfig,
};

const PROTOCOL: u64 = 0x4555_435f_564f_4943;
const START: NetInstant = NetInstant::from_secs(1_000);

pub fn layout() -> ChannelLayout {
    voice_channels(ChannelLayout::builder()).build().unwrap()
}

fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

fn key() -> Key {
    Key::derive("euc voice tests", b"server")
}

fn token(client: u64, now: NetInstant) -> ConnectToken {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&client.to_le_bytes());
    TokenMinter::new(PROTOCOL, key())
        .mint(TokenParams {
            client_id: ClientId(client),
            server_addrs: vec![addr(40_000)],
            created: now.as_secs(),
            expires: now.as_secs() + 30,
            timeout_s: 0,
            user_data: [0; USER_DATA_BYTES],
            client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
            nonce,
        })
        .unwrap()
}

pub struct Seat {
    pub endpoint: Endpoint,
    pub voice: VoiceClient,
    pub events: TransportEvents,
    /// Its connection as the server knows it.
    pub id: ConnectionId,
}

impl Seat {
    pub fn speaker(&self) -> SpeakerId {
        speaker(self.id)
    }
}

/// The speaker id these tests give a connection.
pub fn speaker(id: ConnectionId) -> SpeakerId {
    SpeakerId(id.0 + 1_000)
}

pub struct Match {
    pub now: NetInstant,
    pub server: Endpoint,
    pub relay: VoiceRelay,
    pub seats: Vec<Seat>,
}

impl Match {
    /// A match that `clients` have joined, each added to the relay and in no room yet.
    pub fn new(clients: usize, link: Option<NetConditioner>) -> Self {
        let net = LoopbackNet::new();
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), key());
        desc.config.max_connections = clients as u32;
        desc.config.handshake_burst = 4_096;
        desc.config.handshakes_per_s = 4_096;
        desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        let server = Endpoint::loopback(desc, &net, addr(40_000)).unwrap();
        let channels = VoiceChannels::from_layout(server.layout()).unwrap();
        let mut made = Self {
            now: START,
            server,
            relay: VoiceRelay::new(channels, VoiceRelayConfig::default()),
            seats: Vec::new(),
        };
        // One at a time, so that the seat and the server's id for it go together.
        for i in 0..clients {
            let mut desc = EndpointDesc::client(PROTOCOL, layout());
            desc.conditioner = link.clone();
            let mut endpoint = Endpoint::loopback(desc, &net, addr(41_000 + i as u16)).unwrap();
            endpoint
                .connect(made.now, token(i as u64 + 1, made.now))
                .unwrap();
            let mut events = TransportEvents::default();
            let mut voice = VoiceClient::new(channels);
            let id = loop {
                made.now = made.now.add_millis(5);
                endpoint.poll(made.now, &mut events).unwrap();
                voice.receive(&mut endpoint, &events, made.now);
                endpoint.flush(made.now).unwrap();
                let mut at_server = TransportEvents::default();
                made.server.poll(made.now, &mut at_server).unwrap();
                made.server.flush(made.now).unwrap();
                if let Some(id) = at_server.connected.first() {
                    break *id;
                }
                assert!(made.now.since(START) < 120_000_000, "never connected");
            };
            made.relay.add_player(id, speaker(id));
            made.seats.push(Seat {
                endpoint,
                voice,
                events,
                id,
            });
        }
        for _ in 0..60 {
            made.step(5, |_, _| {});
        }
        made
    }

    /// `ms` later: the server takes and sends, then every client, then `each` client's own doing.
    pub fn step(&mut self, ms: u64, mut each: impl FnMut(usize, &mut Seat)) {
        self.now = self.now.add_millis(ms);
        let mut events = TransportEvents::default();
        self.server.poll(self.now, &mut events).unwrap();
        self.relay.receive(&mut self.server, &events, self.now);
        self.server.flush(self.now).unwrap();
        for (i, seat) in self.seats.iter_mut().enumerate() {
            seat.events.clear();
            seat.endpoint.poll(self.now, &mut seat.events).unwrap();
            seat.voice
                .receive(&mut seat.endpoint, &seat.events, self.now);
            each(i, seat);
            seat.endpoint.flush(self.now).unwrap();
        }
    }
}
