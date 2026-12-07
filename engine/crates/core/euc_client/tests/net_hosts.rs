//! KERN-35: the engine's two networked hosts over transport's in-memory loopback. A headless
//! `DedicatedServerHost` (telemetry's, on the kernel's networked tick) and a `NetClientLoop`
//! run N ticks with telemetry on: the client reports `net.connect`, `net.stats`,
//! `net.prediction` and, when it quits, `net.disconnect`; the server reports `net.server`. With
//! consent off, or `telemetry.upload` off, neither keeps any. The keys and tokens are fixed test
//! values derived from strings, for the loopback link only, as the netcode plugin tests make them.

use std::collections::BTreeSet;
use std::net::SocketAddr;

use euc_client::{NetClientDesc, NetClientLoop};
use euc_ecs::{World, WorldDesc};
use euc_input::{InputFrame, InputSchema};
use euc_kernel::{AppDesc, AppMode, ManualLoopClock};
use euc_netcode::{netcode_channels, InputRequest, NetcodeConfig, Prediction};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, StepMode};
use euc_replication::{replication_channels, NetClassDesc, ReplicationConfig, ReplicationRegistry};
use euc_telemetry::{
    BuildId, Consent, DedicatedServerDesc, DedicatedServerHost, EventRegistry, ServerTelemetryDesc,
    SessionId, TelemetryClient, TelemetrySettings,
};
use euc_transport::{
    ChannelLayout, ClientId, ConnectToken, Endpoint, EndpointDesc, Key, LoopbackNet, NetClock,
    NetInstant, TokenMinter, TokenParams, USER_DATA_BYTES,
};

const PROTOCOL: u64 = 0x4555_435f_4b33_3500;
const START: NetInstant = NetInstant::from_secs(1_000);
const SERVER_PORT: u16 = 44_100;
const CLIENT_PORT: u16 = 45_100;
/// Distinctive, so one found in an event is a leak and not a coincidence.
const CLIENT_ID: u64 = 0x5eed_3535_0000_0000;
const HZ: u32 = 60;
const DT: f64 = 1.0 / 60.0;
/// Ticks the session runs: 5 s.
const TICKS: u32 = 300;
/// The tick the client quits on: 4 s in.
const QUIT: u32 = 240;
const SEATS: usize = 2;

fn schema() -> InputSchema {
    InputSchema::new(&["jump"], &[("move_x", 8)]).unwrap()
}

fn layout() -> ChannelLayout {
    replication_channels(netcode_channels(ChannelLayout::builder(), &schema()))
        .build()
        .unwrap()
}

fn key() -> Key {
    Key::derive("euc client net host tests", b"server")
}

fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

fn token() -> ConnectToken {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&CLIENT_ID.to_le_bytes());
    TokenMinter::new(PROTOCOL, key())
        .mint(TokenParams {
            client_id: ClientId(CLIENT_ID),
            server_addrs: vec![addr(SERVER_PORT)],
            created: START.as_secs(),
            expires: START.as_secs() + 30,
            timeout_s: 0,
            user_data: [3; USER_DATA_BYTES],
            client_to_server_key: Key::derive("c2s", &CLIENT_ID.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &CLIENT_ID.to_le_bytes()),
            nonce,
        })
        .unwrap()
}

/// A world with physics in `mode` and the registry both sides share.
fn world(mode: StepMode) -> (World, std::sync::Arc<ReplicationRegistry>) {
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        tick_hz: HZ,
        ..PhysicsWorldDesc::default()
    })
    .with_step_mode(mode)
    .install(&mut world)
    .unwrap();
    let mut b = ReplicationRegistry::builder();
    b.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
    let registry = std::sync::Arc::new(b.finish(&mut world).unwrap());
    (world, registry)
}

fn app() -> AppDesc {
    AppDesc {
        mode: AppMode::Test,
        tick_rate: HZ,
        ..AppDesc::default()
    }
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

fn server(net: &LoopbackNet, settings: TelemetrySettings) -> DedicatedServerHost {
    let mut desc = EndpointDesc::server(PROTOCOL, layout(), key());
    desc.crypto.cookie_key = Some(Key::derive("cookie", b"kern-35"));
    let (world, registry) = world(StepMode::Full);
    DedicatedServerHost::new(DedicatedServerDesc {
        app: app(),
        endpoint: Endpoint::loopback(desc, net, addr(SERVER_PORT)).unwrap(),
        clock: NetClock::Simulated { start: START },
        world,
        registry,
        replication: ReplicationConfig::default(),
        prediction: Prediction::new(),
        schema: schema(),
        netcode: NetcodeConfig::default(),
        local_seats: SEATS,
        telemetry: ServerTelemetryDesc {
            registry: EventRegistry::engine().unwrap(),
            settings,
            build: BuildId(0xb1),
        },
    })
    .unwrap()
}

fn client(net: &LoopbackNet) -> NetClientLoop {
    let desc = EndpointDesc::client(PROTOCOL, layout());
    let (world, registry) = world(StepMode::External);
    NetClientLoop::connect(
        NetClientDesc {
            app: app(),
            endpoint: Endpoint::loopback(desc, net, addr(CLIENT_PORT)).unwrap(),
            token: token(),
            clock: NetClock::Simulated { start: START },
            world,
            registry,
            replication: ReplicationConfig::default(),
            prediction: Prediction::new(),
            schema: schema(),
            netcode: NetcodeConfig::default(),
        },
        |_: &InputRequest, _: &mut InputFrame| true,
    )
    .unwrap()
}

struct Run {
    client: Events,
    server: Events,
    connected: bool,
}

/// Runs the session with both sides' telemetry under `settings`: the client quits at
/// [`QUIT`] and the server runs on to [`TICKS`].
fn run(settings: TelemetrySettings) -> Run {
    let net = LoopbackNet::new();
    let mut server = server(&net, settings);
    let mut client = client(&net);
    let client_t = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        settings,
        BuildId(0xb1),
        SessionId(350),
    );
    let mut connected = false;
    for tick in 1..=TICKS {
        server.step_ticks(1);
        if tick < QUIT {
            client.frame(DT, &client_t);
            connected |= client.is_connected();
        } else if tick == QUIT {
            client.quit(&client_t).unwrap();
            assert!(client.is_closed() && !client.is_connected());
        }
    }
    let server_t = kept(&server.telemetry().lock().unwrap());
    Run {
        client: kept(&client_t),
        server: server_t,
        connected,
    }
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
fn the_hosts_report_their_links() {
    let Run {
        client,
        server,
        connected,
    } = run(on());
    assert!(connected, "the client connected");

    // The client: its connect, a sample a second with its prediction, and its quit.
    let names: Vec<&str> = client.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names.first(), Some(&"net.connect"), "{names:?}");
    assert_eq!(names.last(), Some(&"net.disconnect"), "{names:?}");
    let count = |name: &str| names.iter().filter(|n| **n == name).count();
    assert_eq!((count("net.connect"), count("net.disconnect")), (1, 1));
    // Up from about 0.1 s to 4 s at 1 Hz: the first sample opens the window, then one a second.
    assert!((3..=4).contains(&count("net.stats")), "{names:?}");
    assert_eq!(count("net.prediction"), count("net.stats"), "{names:?}");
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
    assert!(stats.1["up_bytes"].as_i64().unwrap() > 0, "input went up");
    assert!(
        stats.1["down_bytes"].as_i64().unwrap() > 0,
        "snapshots came down"
    );
    let (_, end) = client.last().unwrap();
    assert_eq!(end["reason"], "closed", "the client quit");
    assert!(end["seconds"].as_f64().unwrap() > 3.0, "{end}");

    // The server: one aggregate a second, nothing about one connection.
    assert!(server.iter().all(|(n, _)| n == "net.server"), "{server:?}");
    assert_eq!(server.len(), 5, "t = 0.017, about 1, 2, 3 and 4 s");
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
        assert_eq!(props["bots"], SEATS as i64, "the host's local seats");
    }
    let connections: Vec<i64> = server
        .iter()
        .map(|(_, p)| p["connections"].as_i64().unwrap())
        .collect();
    assert_eq!(connections, [0, 1, 1, 1, 0], "the client quit at 4 s");
    let sum = |key: &str| -> i64 { server.iter().map(|(_, p)| p[key].as_i64().unwrap()).sum() };
    assert_eq!((sum("connects"), sum("disconnects")), (1, 1));
    assert_eq!(sum("timeouts"), 0, "the quit was a goodbye, not a timeout");

    // Nothing that names a machine, a connection or a player.
    let all = client
        .iter()
        .chain(&server)
        .map(|(n, p)| format!("{n} {p}"))
        .collect::<Vec<_>>()
        .join("\n");
    for needle in [
        "127.0.0.1".to_string(),
        SERVER_PORT.to_string(),
        CLIENT_PORT.to_string(),
        CLIENT_ID.to_string(),
        format!("{CLIENT_ID:x}"),
        "token".to_string(),
        "addr".to_string(),
    ] {
        assert!(!all.contains(&needle), "{needle} is in an event:\n{all}");
    }
}

#[test]
fn without_consent_neither_host_keeps_anything() {
    let off = TelemetrySettings {
        consent: Consent::None,
        ..on()
    };
    let run = run(off);
    assert!(run.connected, "the session ran");
    assert_eq!((run.client, run.server), (Vec::new(), Vec::new()));
}

#[test]
fn with_upload_off_neither_host_keeps_anything() {
    let off = TelemetrySettings {
        upload: false,
        ..on()
    };
    let run = run(off);
    assert!(run.connected, "the session ran");
    assert_eq!((run.client, run.server), (Vec::new(), Vec::new()));
}

/// The server host on the kernel's server tick loop (KERN-10) with a manual clock: each tick
/// steps the telemetry after the poll, so the first tick's `net.server` is kept.
#[test]
fn the_server_host_runs_on_the_server_tick_loop() {
    let net = LoopbackNet::new();
    let mut server = server(&net, on());
    assert!(server
        .app()
        .frame_loop()
        .callbacks()
        .any(|(_, name)| name == euc_telemetry::SERVER_TELEMETRY));
    let mut clock = ManualLoopClock::new(0);
    let ticks = std::cell::Cell::new(0u32);
    let summary = server
        .run(
            &mut clock,
            || ticks.get() >= 10,
            |_| ticks.set(ticks.get() + 1),
        )
        .unwrap();
    assert_eq!(summary.ticks, 10);
    let telemetry = server.telemetry().lock().unwrap();
    let raw = telemetry.sink().drain(usize::MAX);
    assert_eq!(raw.len(), 1, "one report a second");
    // The server's session is this run's, never one it was given.
    assert_eq!(raw[0].session, SessionId::for_this_run());
    let json = EventRegistry::engine().unwrap().to_json(&raw[0]).unwrap();
    assert_eq!(json["name"], "net.server");
    assert_eq!(json["props"]["bots"], SEATS as i64);
    assert_eq!(json["props"]["connections"], 0);
    drop(telemetry);
    server.shutdown();
}
