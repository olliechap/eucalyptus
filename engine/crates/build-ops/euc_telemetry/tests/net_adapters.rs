//! The `net` adapters on a real loopback link (TELE-04): a server, five clients and twelve
//! local seats. Transport's and netcode's own types go in; what comes out, all the way to the
//! local ingest, holds no address, port, connection id or client id.

use std::net::SocketAddr;
use std::sync::Arc;

use euc_netcode::{InterpolationClock, InterpolationConfig, LocalSeats, PredictionStats};
use euc_reflect::settings::SettingValue;
use euc_telemetry::*;
use euc_transport::{
    Channel, ChannelId, ChannelLayout, ClientId, ConnectToken, DatagramIo, DisconnectReason,
    Endpoint, EndpointDesc, Key, LoopbackIo, LoopbackNet, NetInstant, TokenMinter, TokenParams,
    TransportError, TransportEvents, USER_DATA_BYTES,
};

const PROTOCOL: u64 = 0x4555_435f_5445_4c45;
const SERVER_PORT: u16 = 40_000;
const CLIENT_PORT: u16 = 41_000;
/// Distinctive, so one found in an upload is a leak and not a coincidence.
const CLIENT_ID: u64 = 0x5eed_0000_0000_0000;
const CLIENTS: usize = 5;
const START: NetInstant = NetInstant::from_secs(1_000);
const STEP_MS: u64 = 16;

fn layout() -> ChannelLayout {
    ChannelLayout::builder()
        .channel("input", Channel::Unreliable, 10)
        .channel("events", Channel::Reliable { ordered: true }, 6)
        .build()
        .unwrap()
}

fn key() -> Key {
    Key::derive("euc telemetry tests", b"server")
}

fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

fn token(client: u64) -> ConnectToken {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&client.to_le_bytes());
    TokenMinter::new(PROTOCOL, key())
        .mint(TokenParams {
            client_id: ClientId(client),
            server_addrs: vec![addr(SERVER_PORT)],
            created: START.as_secs(),
            expires: START.as_secs() + 30,
            timeout_s: 0,
            user_data: [7; USER_DATA_BYTES],
            client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
            nonce,
        })
        .unwrap()
}

fn telemetry(ingest: &IngestServer, session: u64) -> TelemetryClient {
    let mut c = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        TelemetrySettings {
            consent: Consent::Full,
            upload: true,
            perf_hz: 1,
            ..TelemetrySettings::default()
        },
        BuildId(0xb1),
        SessionId(session),
    );
    c.set_uploader(Uploader::new(
        Box::new(HttpTransport::loopback(ingest.addr()).unwrap()),
        None,
    ));
    c
}

fn ok(_: &str, _: &SettingValue) -> Result<(), String> {
    Ok(())
}

#[test]
fn every_disconnect_reason_has_a_code() {
    use DisconnectReason as R;
    let pairs = [
        (R::Timeout, DisconnectCode::Timeout),
        (R::Closed, DisconnectCode::Closed),
        (R::Kicked, DisconnectCode::Removed),
        (R::Banned, DisconnectCode::Removed),
        (R::TokenExpired, DisconnectCode::TokenExpired),
        (R::ProtocolError, DisconnectCode::ProtocolError),
        (R::ServerFull, DisconnectCode::ServerFull),
        (R::LayoutMismatch, DisconnectCode::LayoutMismatch),
    ];
    for (reason, code) in pairs {
        assert_eq!(DisconnectCode::from(reason), code, "{reason:?}");
    }
}

#[test]
fn a_prediction_sample_reads_netcodes_counters() {
    let stats = PredictionStats {
        rollbacks: 3,
        ticks_resimulated: 17,
        resyncs: 1,
        too_old: 2,
        ..PredictionStats::default()
    };
    let clock = InterpolationClock::new(InterpolationConfig::default());
    let sample = PredictionSample::from_netcode(&stats, &clock);
    assert_eq!(
        (
            sample.rollbacks,
            sample.resimulated,
            sample.resyncs,
            sample.too_old
        ),
        (3, 17, 1, 2)
    );
    assert_eq!(sample.interp_delay_ms, clock.delay_ms());
    assert_eq!(
        (sample.interp_frames, sample.interp_starved),
        (clock.stats().frames, clock.stats().starved_frames)
    );
}

/// A browser player's IO as the WebTransport gateway relays it (TRAN-35): a relay frame naming
/// the player in front of every datagram, so the server's connection carries the player's own
/// address in `peer_addr`.
struct Relayed {
    inner: LoopbackIo,
    player: SocketAddr,
}

impl DatagramIo for Relayed {
    fn send(&mut self, now: NetInstant, to: SocketAddr, data: &[u8]) -> Result<(), TransportError> {
        let mut framed = vec![0u8; euc_transport::relay::MAX_RELAY_FRAME + data.len()];
        let n = euc_transport::relay::write_relay_frame(self.player, &mut framed).unwrap();
        framed.truncate(n + data.len());
        framed[n..].copy_from_slice(data);
        self.inner.send(now, to, &framed)
    }

    fn recv(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        self.inner.recv(now, buf)
    }

    fn local_addr(&self) -> SocketAddr {
        self.player
    }
}

fn player(i: usize) -> SocketAddr {
    SocketAddr::from(([203, 0, 113, 40 + i as u8], 52_000 + i as u16))
}

#[test]
fn a_real_link_is_reported_without_its_address_or_ids() {
    real_link_without_address_or_ids(false);
}

/// The same with every client relayed by a trusted gateway (TRAN-35, ruling C3): the players'
/// own addresses never reach an event either.
#[test]
fn a_relayed_link_is_reported_without_the_players_address() {
    real_link_without_address_or_ids(true);
}

fn real_link_without_address_or_ids(relayed: bool) {
    let ingest = IngestServer::start(
        Arc::new(EventRegistry::engine().unwrap()),
        SymbolIndex::new(),
    )
    .unwrap();
    let mut server_telemetry = telemetry(&ingest, 100);
    let mut client_telemetry = telemetry(&ingest, 200);

    let net = LoopbackNet::new();
    let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), key());
    sdesc.crypto.cookie_key = Some(Key::derive("cookie", b"telemetry"));
    if relayed {
        sdesc.trusted_gateways = vec![addr(SERVER_PORT).ip()];
    }
    let mut server = Endpoint::loopback(sdesc, &net, addr(SERVER_PORT)).unwrap();
    let mut clients: Vec<Endpoint> = (0..CLIENTS)
        .map(|i| {
            let desc = EndpointDesc::client(PROTOCOL, layout());
            if relayed {
                let io = Relayed {
                    inner: net.socket(addr(CLIENT_PORT + i as u16)).unwrap(),
                    player: player(i),
                };
                Endpoint::new(desc, Box::new(io)).unwrap()
            } else {
                Endpoint::loopback(desc, &net, addr(CLIENT_PORT + i as u16)).unwrap()
            }
        })
        .collect();
    let mut seats = LocalSeats::default();
    for _ in 0..12 {
        seats.open().unwrap();
    }

    let mut reporter = NetReporter::new();
    let mut server_reporter = ServerNetReporter::new();
    let ids: Vec<_> = clients
        .iter_mut()
        .enumerate()
        .map(|(i, c)| c.connect(START, token(CLIENT_ID + i as u64)).unwrap())
        .collect();
    reporter.connecting(0.0);
    // Handshakes have not finished: a connecting slot is not a link.
    assert_eq!(server_links(&server).count(), 0);
    assert_eq!(server_bots(&seats), 12);

    let mut ev = TransportEvents::default();
    let mut removed = None;
    for step in 1..=250u64 {
        let now = START.add_millis(step * STEP_MS);
        let now_s = (step * STEP_MS) as f64 / 1000.0;
        for (i, c) in clients.iter_mut().enumerate() {
            if let Some(conn) = c.connection_mut(ids[i]).filter(|c| c.is_connected()) {
                conn.send(ChannelId(0), &[i as u8; 40]).unwrap();
            }
            c.flush(now).unwrap();
        }
        server.poll(now, &mut ev).unwrap();
        for _ in &ev.connected {
            server_reporter.connected();
        }
        for (_, reason) in &ev.disconnected {
            server_reporter.disconnected((*reason).into());
        }
        // After three seconds the server removes the first client.
        if step == 190 {
            let id = server
                .connections()
                .find(|c| c.client_id() == ClientId(CLIENT_ID))
                .map(|c| c.id())
                .unwrap();
            server.disconnect(id, DisconnectReason::Kicked);
            server_reporter.disconnected(DisconnectReason::Kicked.into());
        }
        if server_reporter.due(now_s) {
            server_reporter.report(
                &server_telemetry,
                now_s,
                server_links(&server),
                server_bots(&seats),
            );
        }
        server.flush(now).unwrap();
        for (i, c) in clients.iter_mut().enumerate() {
            c.poll(now, &mut ev).unwrap();
            if i != 0 {
                continue;
            }
            if ev.connected.contains(&ids[0]) {
                let mtu = c.connection(ids[0]).unwrap().stats().mtu;
                reporter.connected(&client_telemetry, now_s, mtu).unwrap();
            }
            if let Some((_, reason)) = ev.disconnected.iter().find(|(id, _)| *id == ids[0]) {
                removed = Some(*reason);
                reporter
                    .disconnected(&client_telemetry, now_s, (*reason).into())
                    .unwrap();
            } else if let Some(conn) = c.connection(ids[0]).filter(|c| c.is_connected())
                && reporter.due(&client_telemetry, now_s)
            {
                reporter.sample(&client_telemetry, now_s, &conn.stats().into(), None);
            }
        }
    }
    assert_eq!(removed, Some(DisconnectReason::Kicked));
    if relayed {
        assert!(server
            .connections()
            .all(|c| c.peer_addr().ip() != c.remote_addr().ip()));
        assert!(server.counters().relay_frames > 0);
    }
    assert_eq!(server_links(&server).count(), CLIENTS - 1);

    for t in [&mut server_telemetry, &mut client_telemetry] {
        let upload = t.tick(1_000.0, ok).upload.unwrap();
        assert_eq!(upload.refused, 0);
    }
    let registry = EventRegistry::engine().unwrap();
    let store = ingest.store();
    assert_eq!(store.rejected, 0);
    let named = |session: u64| -> Vec<(String, serde_json::Value)> {
        store
            .events()
            .into_iter()
            .filter(|e| e.session == SessionId(session))
            .map(|e| {
                let json = registry.to_json(e).unwrap();
                (
                    json["name"].as_str().unwrap().to_string(),
                    json["props"].clone(),
                )
            })
            .collect()
    };

    // The server: one aggregate a second, and nothing about one connection.
    let from_server = named(100);
    assert_eq!(from_server.len(), 4, "t = 0.016, 1.024, 2.032, 3.04");
    assert!(from_server.iter().all(|(n, _)| n == "net.server"));
    let connections: Vec<i64> = from_server
        .iter()
        .map(|(_, p)| p["connections"].as_i64().unwrap())
        .collect();
    assert_eq!(connections, [0, 5, 5, 4]);
    assert!(from_server.iter().all(|(_, p)| p["bots"] == 12));
    assert_eq!(
        from_server
            .iter()
            .map(|(_, p)| p["connects"].as_i64().unwrap())
            .sum::<i64>(),
        5
    );
    assert_eq!(from_server[3].1["disconnects"], 1);
    assert_eq!(from_server[3].1["timeouts"], 0);
    assert!(
        from_server[1].1["down_bytes"].as_i64().unwrap() > 0,
        "the links' real rates"
    );
    assert_eq!(
        from_server[3].1["rtt_p50_ms"], 0.0,
        "four connections: no percentile"
    );

    // The client: its connect, its link each second, and why it ended.
    let from_client = named(200);
    let names: Vec<&str> = from_client.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names.first(), Some(&"net.connect"));
    assert_eq!(names.last(), Some(&"net.disconnect"));
    assert!(names.iter().filter(|n| **n == "net.stats").count() >= 2);
    let (_, connect) = &from_client[0];
    assert!(
        connect["handshake_ms"].as_i64().unwrap() > 0,
        "measured, not assumed"
    );
    assert!(connect["mtu"].as_i64().unwrap() >= 576);
    let stats = from_client.iter().find(|(n, _)| n == "net.stats").unwrap();
    assert!(
        stats.1["up_bytes"].as_i64().unwrap() >= 40 * 50,
        "a second of 40-byte inputs"
    );
    assert_eq!(stats.1["window_ms"], 1008, "63 steps of 16 ms");
    assert_eq!(
        from_client.last().unwrap().1["reason"],
        "removed",
        "kicked is not reported"
    );

    // Nothing that names a machine, a connection or a player, anywhere in what was stored.
    let all = store
        .events()
        .into_iter()
        .map(|e| registry.to_json(e).unwrap().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let mut banned = vec!["127.0.0.1".to_string(), SERVER_PORT.to_string()];
    for i in 0..CLIENTS as u64 {
        banned.push((CLIENT_PORT as u64 + i).to_string());
        banned.push((CLIENT_ID + i).to_string());
        banned.push(format!("{:x}", CLIENT_ID + i));
    }
    for i in 0..CLIENTS {
        banned.push(player(i).ip().to_string());
        banned.push(player(i).port().to_string());
    }
    banned.push("203.0.113".into());
    banned.extend(["kicked", "banned", "addr", "client_id", "connection_id"].map(String::from));
    for needle in banned {
        assert!(
            !all.contains(&needle),
            "{needle} is in an uploaded event:\n{all}"
        );
    }
}
