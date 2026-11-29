//! TELE-23: the host drivers. A headless client and a dedicated server over transport's
//! in-memory loopback, each stepping its driver once a tick after its poll, as an engine host
//! will: `ClientNetTelemetry` reports the client's connection and `ServerNetTelemetry` the
//! server's links, at `telemetry.perf_hz` and `SERVER_REPORT_S`. With consent off, or
//! `telemetry.upload` off, neither keeps anything.

use std::collections::BTreeSet;
use std::net::SocketAddr;

use euc_netcode::{InterpolationClock, InterpolationConfig, LocalSeats, PredictionStats};
use euc_telemetry::*;
use euc_transport::{
    Channel, ChannelId, ChannelLayout, ClientId, ConnectToken, DisconnectReason, Endpoint,
    EndpointDesc, Key, LoopbackNet, NetInstant, TokenMinter, TokenParams, TransportEvents,
    USER_DATA_BYTES,
};

const PROTOCOL: u64 = 0x4555_435f_484f_5354;
const SERVER_PORT: u16 = 40_100;
const CLIENT_PORT: u16 = 41_100;
/// Distinctive, so one found in an event is a leak and not a coincidence.
const CLIENT_ID: u64 = 0x5eed_1111_0000_0000;
const CLIENTS: usize = 2;
const SEATS: usize = 3;
const START: NetInstant = NetInstant::from_secs(1_000);
const STEP_MS: u64 = 16;
const STEPS: u64 = 300;
/// The tick the server removes client 0: about 3.2 s in.
const KICK: u64 = 200;

fn layout() -> ChannelLayout {
    ChannelLayout::builder()
        .channel("input", Channel::Unreliable, 10)
        .build()
        .unwrap()
}

fn key() -> Key {
    Key::derive("euc telemetry host tests", b"server")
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

fn telemetry(settings: TelemetrySettings, session: SessionId) -> TelemetryClient {
    TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        settings,
        BuildId(0xb1),
        session,
    )
}

fn on() -> TelemetrySettings {
    TelemetrySettings {
        consent: Consent::Full,
        upload: true,
        perf_hz: 1,
        ..TelemetrySettings::default()
    }
}

type Events = Vec<(String, serde_json::Value)>;

fn kept(t: &TelemetryClient) -> Events {
    let registry = EventRegistry::engine().unwrap();
    t.sink()
        .drain(usize::MAX)
        .iter()
        .map(|e| {
            let json = registry.to_json(e).unwrap();
            (
                json["name"].as_str().unwrap().to_string(),
                json["props"].clone(),
            )
        })
        .collect()
}

/// Runs the session with both sides' telemetry under `settings`: what each side's sink kept,
/// and every reason a client saw its connection end.
fn run(settings: TelemetrySettings) -> (Events, Events, Vec<DisconnectReason>) {
    let client_t = telemetry(settings, SessionId(200));
    let server_t = telemetry(settings, SessionId::for_this_run());
    let net = LoopbackNet::new();
    let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), key());
    sdesc.crypto.cookie_key = Some(Key::derive("cookie", b"host"));
    let mut server = Endpoint::loopback(sdesc, &net, addr(SERVER_PORT)).unwrap();
    let mut clients: Vec<Endpoint> = (0..CLIENTS)
        .map(|i| {
            let desc = EndpointDesc::client(PROTOCOL, layout());
            Endpoint::loopback(desc, &net, addr(CLIENT_PORT + i as u16)).unwrap()
        })
        .collect();
    let ids: Vec<_> = clients
        .iter_mut()
        .enumerate()
        .map(|(i, c)| c.connect(START, token(CLIENT_ID + i as u64)).unwrap())
        .collect();
    let mut seats = LocalSeats::default();
    for _ in 0..SEATS {
        seats.open().unwrap();
    }
    let prediction = PredictionStats {
        rollbacks: 2,
        ticks_resimulated: 9,
        ..PredictionStats::default()
    };
    let clock = InterpolationClock::new(InterpolationConfig::default());

    let mut client_net = ClientNetTelemetry::new();
    let mut server_net = ServerNetTelemetry::new();
    let (mut sev, mut cev) = (TransportEvents::default(), TransportEvents::default());
    let mut ended = Vec::new();
    for step in 1..=STEPS {
        let now = START.add_millis(step * STEP_MS);
        let now_s = (step * STEP_MS) as f64 / 1000.0;
        for (i, c) in clients.iter_mut().enumerate() {
            if let Some(conn) = c.connection_mut(ids[i]).filter(|c| c.is_connected()) {
                conn.send(ChannelId(0), &[i as u8; 40]).unwrap();
            }
            c.flush(now).unwrap();
        }
        server.poll(now, &mut sev).unwrap();
        if step == KICK {
            let id = server
                .connections()
                .find(|c| c.client_id() == ClientId(CLIENT_ID))
                .map(|c| c.id())
                .unwrap();
            server.disconnect(id, DisconnectReason::Kicked);
        }
        server_net.step(&server_t, &server, &sev, &seats, now_s);
        server.flush(now).unwrap();
        for (i, c) in clients.iter_mut().enumerate() {
            c.poll(now, &mut cev).unwrap();
            ended.extend(cev.disconnected.iter().map(|(_, r)| *r));
            if i == 0 {
                client_net.step(&client_t, c, &cev, Some((&prediction, &clock)), now_s);
            }
        }
    }
    (kept(&client_t), kept(&server_t), ended)
}

fn keys(props: &serde_json::Value) -> BTreeSet<&str> {
    props
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}

fn set<'a>(names: &[&'a str]) -> BTreeSet<&'a str> {
    names.iter().copied().collect()
}

#[test]
fn a_headless_client_and_server_report_their_links() {
    let (client, server, ended) = run(on());
    assert_eq!(ended, [DisconnectReason::Kicked], "client 0 was removed");

    // The client: its connect, a sample a second with its prediction, and why it ended.
    let names: Vec<&str> = client.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names.first(), Some(&"net.connect"), "{names:?}");
    assert_eq!(names.last(), Some(&"net.disconnect"), "{names:?}");
    let count = |name: &str| names.iter().filter(|n| **n == name).count();
    // Up from about 0.1 s to 3.2 s at 1 Hz: the first sample opens the window, then 1.1, 2.1
    // and 3.1 s.
    assert_eq!((count("net.connect"), count("net.disconnect")), (1, 1));
    assert_eq!(count("net.stats"), 3, "{names:?}");
    assert_eq!(count("net.prediction"), 3, "{names:?}");
    for (name, props) in &client {
        let expected = match name.as_str() {
            "net.connect" => set(&["handshake_ms", "mtu"]),
            "net.disconnect" => set(&["reason", "seconds"]),
            "net.stats" => set(&[
                "rtt_ms",
                "loss_pct",
                "down_bytes",
                "up_bytes",
                "jitter_ms",
                "resends",
                "mtu",
                "window_ms",
            ]),
            "net.prediction" => set(&[
                "rollbacks",
                "resimulated",
                "resyncs",
                "too_old",
                "interp_starved_pct",
                "interp_delay_ms",
                "window_ms",
            ]),
            other => panic!("the client emitted {other}"),
        };
        assert_eq!(keys(props), expected, "{name}");
    }
    let (_, connect) = &client[0];
    assert!(connect["handshake_ms"].as_i64().unwrap() > 0, "measured");
    assert!(connect["mtu"].as_i64().unwrap() >= 576);
    let stats = client.iter().find(|(n, _)| n == "net.stats").unwrap();
    assert_eq!(
        stats.1["window_ms"], 1008,
        "63 ticks of 16 ms: telemetry.perf_hz"
    );
    assert!(stats.1["up_bytes"].as_i64().unwrap() >= 40 * 60);
    // The counters did not move after the first window opened.
    let prediction = client.iter().find(|(n, _)| n == "net.prediction").unwrap();
    assert_eq!(prediction.1["rollbacks"], 0);
    let (_, end) = client.last().unwrap();
    assert_eq!(end["reason"], "removed", "kicked is not reported");
    assert!(end["seconds"].as_f64().unwrap() > 3.0);

    // The server: one aggregate a second (`SERVER_REPORT_S`), nothing about one connection.
    assert!(server.iter().all(|(n, _)| n == "net.server"));
    assert_eq!(server.len(), 5, "t = 0.016, 1.024, 2.032, 3.04, 4.048");
    for (_, props) in &server {
        assert_eq!(
            keys(props),
            set(&[
                "connections",
                "bots",
                "rtt_p50_ms",
                "rtt_p95_ms",
                "loss_pct",
                "up_bytes",
                "down_bytes",
                "connects",
                "disconnects",
                "timeouts",
            ])
        );
        assert_eq!(
            props["bots"], SEATS as i64,
            "local seats are bots, never links"
        );
    }
    let connections: Vec<i64> = server
        .iter()
        .map(|(_, p)| p["connections"].as_i64().unwrap())
        .collect();
    assert_eq!(connections, [0, 2, 2, 2, 1]);
    let sum = |key: &str| -> i64 { server.iter().map(|(_, p)| p[key].as_i64().unwrap()).sum() };
    assert_eq!((sum("connects"), sum("disconnects")), (CLIENTS as i64, 1));
    assert_eq!(sum("timeouts"), 0);

    // Nothing that names a machine, a connection or a player.
    let all = client
        .iter()
        .chain(&server)
        .map(|(n, p)| format!("{n} {p}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut banned = vec!["127.0.0.1".to_string(), SERVER_PORT.to_string()];
    for i in 0..CLIENTS as u64 {
        banned.push((u64::from(CLIENT_PORT) + i).to_string());
        banned.push((CLIENT_ID + i).to_string());
        banned.push(format!("{:x}", CLIENT_ID + i));
    }
    banned.extend(["kicked", "addr", "client_id", "connection_id", "token"].map(String::from));
    for needle in banned {
        assert!(!all.contains(&needle), "{needle} is in an event:\n{all}");
    }
}

#[test]
fn without_consent_nothing_is_kept() {
    let off = TelemetrySettings {
        consent: Consent::None,
        ..on()
    };
    let (client, server, ended) = run(off);
    assert_eq!(ended, [DisconnectReason::Kicked], "the session ran");
    assert_eq!((client, server), (Vec::new(), Vec::new()));
}

#[test]
fn with_upload_off_nothing_is_kept() {
    let off = TelemetrySettings {
        upload: false,
        ..on()
    };
    let (client, server, ended) = run(off);
    assert_eq!(ended, [DisconnectReason::Kicked], "the session ran");
    assert_eq!((client, server), (Vec::new(), Vec::new()));
}

/// TELE-23 review N3: a followed connection that vanishes from the endpoint without the host
/// passing a `disconnected` event (here the host drops the poll's events on that tick) is let
/// go, so the client's next connection is reported as a new life.
#[test]
fn a_link_that_vanishes_without_an_event_is_let_go() {
    let client_t = telemetry(on(), SessionId(201));
    let net = LoopbackNet::new();
    let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), key());
    sdesc.crypto.cookie_key = Some(Key::derive("cookie", b"host"));
    let mut server = Endpoint::loopback(sdesc, &net, addr(SERVER_PORT)).unwrap();
    let desc = EndpointDesc::client(PROTOCOL, layout());
    let mut client = Endpoint::loopback(desc, &net, addr(CLIENT_PORT)).unwrap();
    let first = client.connect(START, token(CLIENT_ID)).unwrap();
    let mut client_net = ClientNetTelemetry::new();
    let (mut sev, mut cev) = (TransportEvents::default(), TransportEvents::default());
    let none = TransportEvents::default();
    let mut vanished = None;
    let mut second = None;
    for step in 1..=STEPS {
        let now = START.add_millis(step * STEP_MS);
        let now_s = (step * STEP_MS) as f64 / 1000.0;
        client.flush(now).unwrap();
        server.poll(now, &mut sev).unwrap();
        if step == KICK / 2 {
            let id = server.connections().next().map(|c| c.id()).unwrap();
            server.disconnect(id, DisconnectReason::Kicked);
        }
        server.flush(now).unwrap();
        client.poll(now, &mut cev).unwrap();
        let ended = cev.disconnected.iter().any(|(id, _)| *id == first);
        if ended {
            vanished = Some(step);
            assert!(client.connection(first).is_none(), "the connection is gone");
        }
        // The host misses the event that said so.
        let events = if ended { &none } else { &cev };
        client_net.step(&client_t, &client, events, None, now_s);
        if vanished.is_some_and(|v| step == v + 5) {
            second = Some(client.connect(now, token(CLIENT_ID + 7)).unwrap());
        }
    }
    assert!(vanished.is_some(), "the server's kick reached the client");
    let second = second.unwrap();
    assert!(client.connection(second).is_some_and(|c| c.is_connected()));
    let events = kept(&client_t);
    let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
    let count = |name: &str| names.iter().filter(|n| **n == name).count();
    assert_eq!(
        count("net.connect"),
        2,
        "the second life was found: {names:?}"
    );
    assert_eq!(count("net.disconnect"), 0, "no reason was seen: {names:?}");
    assert_eq!(names.last(), Some(&"net.stats"), "{names:?}");
}
