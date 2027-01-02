//! KERN-35: the engine's two networked hosts over transport's in-memory loopback. A headless
//! `DedicatedServerHost` (`euc_server`'s since KERN-38, on the kernel's networked tick; its
//! run on the server tick loop alone is `euc_server/tests/server_loop.rs`) and a `NetClientLoop`
//! run N ticks with telemetry on: the client reports `net.connect`, `net.stats`,
//! `net.prediction` and, when it quits, `net.disconnect`; the server reports `net.server`. With
//! consent off, or `telemetry.upload` off, neither keeps any. With crash-only consent
//! (`Consent::Crashes`, the one partial level; KERN-40) neither keeps a network event, and each
//! keeps the one crash event the test emits through its own telemetry client. The keys and tokens are fixed test
//! values derived from strings, for the loopback link only, as the netcode plugin tests make them.

use std::collections::BTreeSet;
use std::net::SocketAddr;

use euc_client::{NetClientDesc, NetClientLoop};
use euc_direct_join::{DirectJoin, JoinStep};
use euc_ecs::{World, WorldDesc};
use euc_input::{InputFrame, InputSchema};
use euc_kernel::{AppDesc, AppMode, JobMode, JobSystem};
use euc_netcode::{netcode_channels, InputRequest, NetcodeConfig, Prediction};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, StepMode};
use euc_platform::joining::{JoinTarget, StoreId};
use euc_platform::{LocalStore, LocalTown, PlatformServices, ServiceEvent};
use euc_replication::{replication_channels, NetClassDesc, ReplicationConfig, ReplicationRegistry};
use euc_server::hosted::{BanFile, HostedGame, HostedServer, HostedSettings};
use euc_server::{DedicatedServerDesc, DedicatedServerHost, ServerTelemetryDesc};
use euc_telemetry::{
    BuildId, Consent, EventRegistry, Prop, SessionId, TelemetryClient, TelemetrySettings,
};
use euc_transport::{
    ChannelLayout, ClientId, ConnectToken, Endpoint, EndpointDesc, Key, LoopbackNet, NetClock,
    NetInstant, PlayerIdentity, TokenMinter, TokenParams, USER_DATA_BYTES,
};
use euc_voice::{
    voice_channels, RoomId, RoomKind, RoomPart, SpeakerId, VoiceChannels, VoiceClient,
    VoiceRelayConfig, VoiceServerPlugin,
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
    let game = replication_channels(netcode_channels(ChannelLayout::builder(), &schema()));
    voice_channels(game).build().unwrap()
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
fn world(
    mode: StepMode,
    jobs: Option<&std::sync::Arc<JobSystem>>,
) -> (World, std::sync::Arc<ReplicationRegistry>) {
    let mut world = World::new(WorldDesc::default());
    let mut physics = PhysicsPlugin::new(PhysicsWorldDesc {
        tick_hz: HZ,
        ..PhysicsWorldDesc::default()
    })
    .with_step_mode(mode);
    if let Some(jobs) = jobs {
        physics = physics.with_jobs(std::sync::Arc::clone(jobs));
    }
    physics.install(&mut world).unwrap();
    let mut b = ReplicationRegistry::builder();
    b.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
    let registry = std::sync::Arc::new(b.finish(&mut world).unwrap());
    (world, registry)
}

fn app(jobs: Option<&std::sync::Arc<JobSystem>>) -> AppDesc {
    AppDesc {
        mode: AppMode::Test,
        tick_rate: HZ,
        job_mode: jobs.map_or(JobMode::Normal, |j| j.mode()),
        // A given pool's own worker count stands (KERN-41 checks the mode).
        workers: jobs.map_or(AppDesc::default().workers, |_| None),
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
    server_on(net, settings, None)
}

/// [`server`], its app and its world's physics on `jobs` when given (KERN-43).
fn server_on(
    net: &LoopbackNet,
    settings: TelemetrySettings,
    jobs: Option<&std::sync::Arc<JobSystem>>,
) -> DedicatedServerHost {
    let mut desc = EndpointDesc::server(PROTOCOL, layout(), key());
    desc.crypto.cookie_key = Some(Key::derive("cookie", b"kern-35"));
    server_at(net, settings, jobs, desc)
}

fn server_at(
    net: &LoopbackNet,
    settings: TelemetrySettings,
    jobs: Option<&std::sync::Arc<JobSystem>>,
    desc: EndpointDesc,
) -> DedicatedServerHost {
    let (world, registry) = world(StepMode::Full, jobs);
    DedicatedServerHost::new(DedicatedServerDesc {
        app: app(jobs),
        jobs: jobs.cloned(),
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
            build: Some(BuildId(0xb1)),
        },
    })
    .unwrap()
}

fn client(net: &LoopbackNet) -> NetClientLoop {
    client_on(net, None)
}

/// [`client`], its app and its world's physics on `jobs` when given (KERN-43).
fn client_on(net: &LoopbackNet, jobs: Option<&std::sync::Arc<JobSystem>>) -> NetClientLoop {
    client_with(net, jobs, token())
}

fn client_with(
    net: &LoopbackNet,
    jobs: Option<&std::sync::Arc<JobSystem>>,
    token: ConnectToken,
) -> NetClientLoop {
    let desc = EndpointDesc::client(PROTOCOL, layout());
    let (world, registry) = world(StepMode::External, jobs);
    NetClientLoop::connect(
        NetClientDesc {
            app: app(jobs),
            jobs: jobs.cloned(),
            endpoint: Endpoint::loopback(desc, net, addr(CLIENT_PORT)).unwrap(),
            token,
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
    /// Events each side's sink refused for consent, (client, server): what a host offered
    /// that its consent did not cover.
    refused: (u64, u64),
}

/// Runs the session with both sides' telemetry under `settings`: the client quits at
/// [`QUIT`] and the server runs on to [`TICKS`].
fn run(settings: TelemetrySettings) -> Run {
    run_with(settings, None)
}

/// The tick [`run_with`] emits its crash events on: connected, before the quit.
const CRASH_TICK: u32 = 120;

/// [`run`], and with `crash` set, emits one `crash` event at [`CRASH_TICK`] through each
/// side's own telemetry client (the client's, and the one the server host reports to).
fn run_with(settings: TelemetrySettings, crash: Option<&str>) -> Run {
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
        if let (Some(frame), CRASH_TICK) = (crash, tick) {
            let props = [
                ("top_frame", Prop::Str(frame.into())),
                ("frames", Prop::Int(3)),
            ];
            let time = f64::from(tick) * DT;
            assert!(
                client_t.emit("crash", time, &props).unwrap(),
                "client crash"
            );
            let server_t = server.telemetry().lock().unwrap();
            assert!(
                server_t.emit("crash", time, &props).unwrap(),
                "server crash"
            );
        }
        if tick < QUIT {
            client.frame(DT, &client_t);
            connected |= client.is_connected();
        } else if tick == QUIT {
            client.quit(&client_t).unwrap();
            assert!(client.is_closed() && !client.is_connected());
        }
    }
    let server_refused = server.telemetry().lock().unwrap().sink().stats().refused;
    let server_t = kept(&server.telemetry().lock().unwrap());
    Run {
        refused: (client_t.sink().stats().refused, server_refused),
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
        ..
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

/// KERN-40 (`reviews/kern40-consent-ruling.md`): at `Consent::Crashes` the sinks are live and
/// keep crash events, so a host gate written as "anything allowed" instead of the event's own
/// class would offer network events here, where the consent-off test cannot tell. The sink
/// refuses them too, so the test also holds each sink's refusals at 0: the hosts never build
/// an event their consent does not cover.
#[test]
fn with_crash_consent_the_hosts_keep_only_crashes() {
    let crashes = TelemetrySettings {
        consent: Consent::Crashes,
        ..on()
    };
    let run = run_with(crashes, Some("kern40_frame"));
    assert!(run.connected, "the session ran");
    assert_eq!(
        run.refused,
        (0, 0),
        "a host offered an event its consent does not cover"
    );
    let registry = EventRegistry::engine().unwrap();
    for (side, events) in [("client", &run.client), ("server", &run.server)] {
        let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
        // Exactly the crash this side emitted: no net.connect, net.disconnect, net.stats,
        // net.prediction or net.server, and no other class.
        assert_eq!(names, ["crash"], "{side}");
        for (name, _) in events {
            let class = registry.schema(registry.id(name).unwrap()).unwrap().class;
            assert_eq!(
                class,
                euc_telemetry::EventClass::Crash,
                "{side} kept {name}"
            );
        }
        let (_, props) = &events[0];
        assert_eq!(props["top_frame"], "kern40_frame", "{side}");
        assert_eq!(props["frames"], 3, "{side}");
    }
    // Nothing kept names a machine, a connection or a player.
    let all = run
        .client
        .iter()
        .chain(&run.server)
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
fn with_upload_off_neither_host_keeps_anything() {
    let off = TelemetrySettings {
        upload: false,
        ..on()
    };
    let run = run(off);
    assert!(run.connected, "the session ran");
    assert_eq!((run.client, run.server), (Vec::new(), Vec::new()));
}

/// KERN-43: a Deterministic dedicated server and client loop, each given a pool its world's
/// physics was installed on (`PhysicsPlugin::with_jobs`), pass netcode's job-mode check (PHYS-47)
/// and run on that one pool: the app's pool is the world's `SimJobs` pool. Before KERN-43 the
/// hosts made their own pool, so netcode refused such a world or the game ran two pools.
#[test]
fn deterministic_hosts_run_on_the_pool_their_worlds_share() {
    let pool = || {
        std::sync::Arc::new(JobSystem::with_mode(
            2,
            JobMode::Deterministic {
                single_thread: false,
            },
        ))
    };
    let (server_pool, client_pool) = (pool(), pool());
    let net = LoopbackNet::new();
    let mut server = server_on(&net, on(), Some(&server_pool));
    let mut client = client_on(&net, Some(&client_pool));
    let one_pool = |app: &euc_kernel::App, world: &std::sync::Mutex<World>, pool| {
        let world = world.lock().unwrap();
        let sim = &world.resource::<euc_physics::SimJobs>().unwrap().0;
        std::sync::Arc::ptr_eq(app.shared_jobs(), pool) && std::sync::Arc::ptr_eq(sim, pool)
    };
    assert!(one_pool(server.app(), server.world(), &server_pool));
    assert!(one_pool(client.app(), client.world(), &client_pool));
    let client_t = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        on(),
        BuildId(0xb1),
        SessionId(43),
    );
    let mut connected = false;
    for _ in 0..QUIT {
        server.step_ticks(1);
        client.frame(DT, &client_t);
        connected |= client.is_connected();
    }
    assert!(connected);
    assert!(one_pool(client.app(), client.world(), &client_pool));
}

/// ONLN-33: the voice relay in the dedicated server's frame, and a client's voice beside its
/// net loop, as a game puts them together.
#[test]
fn a_game_on_the_hosts_gives_a_player_the_floor() {
    const FLOOR: RoomId = RoomId(0);
    let net = LoopbackNet::new();
    let mut server = server(&net, TelemetrySettings::default());
    let plugin = VoiceServerPlugin::new(
        server.endpoint().clone(),
        server.events().clone(),
        server.poll_time().clone(),
        VoiceRelayConfig::default(),
    )
    .unwrap();
    server.app_mut().add_plugin(&plugin).unwrap();
    let voice_server = plugin.handle();
    voice_server.relay().add_room(FLOOR, RoomKind::Floor);

    let mut client = client(&net);
    let mut voice = VoiceClient::new(VoiceChannels::from_layout(&layout()).unwrap());
    voice.set_microphone(true);
    let telemetry = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        TelemetrySettings::default(),
        BuildId(0xb1),
        SessionId(351),
    );
    let mut sent = 0;
    for _ in 0..180 {
        server.step_ticks(1);
        {
            let mut relay = voice_server.relay();
            for player in &server.events().lock().unwrap().connected {
                relay.add_player(*player, SpeakerId(7));
                relay.join(FLOOR, *player, RoomPart::BOTH).unwrap();
            }
            if relay.floor(FLOOR).is_none()
                && let Some(next) = relay.ready(FLOOR).first()
            {
                let time = std::time::Duration::from_secs(10);
                relay.give_floor(FLOOR, *next, time).unwrap();
            }
        }
        client.frame(DT, &telemetry);
        let now = client.poll_time();
        let mut endpoint = client.endpoint().lock().unwrap();
        voice.receive(&mut endpoint, &client.events().lock().unwrap(), now);
        if voice
            .floor(FLOOR)
            .is_some_and(|f| f.speaker == SpeakerId(7))
        {
            voice.send(&mut endpoint, FLOOR, sent, &[0x48, 1, 2]);
            sent += 1;
        }
    }
    let counts = voice_server.relay().counts();
    assert!(sent > 60, "{sent} sent");
    assert!(counts.frames_in >= 50, "{counts:?}");
    assert_eq!(counts.refused, 0, "{counts:?}");
}

/// ONLN-34: a server with no online services lets a store's player in by itself, and sends them
/// away again.
#[test]
fn a_player_joins_a_server_on_the_hosts_through_a_store() {
    let town = LocalTown::default();
    let target: JoinTarget = format!("euc1/9/127.0.0.1:{SERVER_PORT}").parse().unwrap();
    let place = town.open_server(target);
    let net = LoopbackNet::new();
    let files = euc_verify_harness::scratch_dir("net_hosts_hosted");
    let game = HostedGame {
        app_id: 0,
        protocol_id: PROTOCOL,
        version: "1.0.0.0".into(),
        description: "A test".into(),
        most_players: 100,
        map: "harbour".into(),
        port: SERVER_PORT,
        query_port: SERVER_PORT + 1,
        keys: Vec::new(),
    };
    let settings = HostedSettings::load_or_create(&files.path().join("server.txt"), &game);
    let bans = BanFile::at(files.path().join("bans.txt"));
    let mut hosted = HostedServer::start_in_town(settings.unwrap(), bans, game, place).unwrap();
    let desc = hosted.endpoint_desc(layout());
    let mut server = server_at(&net, TelemetrySettings::default(), None, desc);
    hosted.open(&mut server).unwrap();

    let telemetry = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        TelemetrySettings::default(),
        BuildId(0xb1),
        SessionId(352),
    );
    let join_in = |server: &mut DedicatedServerHost, hosted: &mut HostedServer| {
        let mut store = LocalStore::at("nothing is written here").in_town(&town, StoreId(5));
        let mut join = DirectJoin::start(&mut store, target, PROTOCOL, "", START).unwrap();
        let mut client: Option<NetClientLoop> = None;
        for _ in 0..180 {
            server.step_ticks(1);
            hosted.tick();
            for c in &server.events().lock().unwrap().connected {
                assert_eq!(hosted.player(*c), Some(PlayerIdentity::Local(5)));
                hosted.set_name(*c, "Ash\n");
            }
            if let Some(client) = &mut client {
                client.frame(DT, &telemetry);
                continue;
            }
            let mut said = Vec::new();
            store.pump(&mut said);
            for event in said {
                if let ServiceEvent::Join(news) = event {
                    join.news(&mut store, &news);
                }
            }
            if let JoinStep::ComeIn(token) = join.poll(&mut store, START) {
                client = Some(client_with(&net, None, *token));
            }
        }
        let client = client.unwrap();
        assert!(client.is_connected());
        client
    };

    let mut client = join_in(&mut server, &mut hosted);
    assert_eq!(hosted.command("players"), "1 of 100\nlocal:5 Ash");
    let other_store = hosted.command("ban steam:5");
    assert!(other_store.contains("another store"), "{other_store}");
    assert_eq!(hosted.command("kick local:6"), "they are not in");
    assert_eq!(hosted.command(" ban local:5 pushed everyone "), "done");
    for _ in 0..60 {
        server.step_ticks(1);
        hosted.tick();
        client.frame(DT, &telemetry);
    }
    assert!(!client.is_connected());
    assert_eq!(server.endpoint().lock().unwrap().connected_count(), 0);
    let said = hosted.command("status");
    assert_eq!(said, "0 of 100 players; 1 let in, 1 sent away");
    let bans = std::fs::read_to_string(files.path().join("bans.txt")).unwrap();
    assert!(bans.ends_with("\nlocal:5 pushed everyone\n"), "{bans}");

    drop(client);

    // The server stops, and its players hear of it at once.
    assert_eq!(hosted.command("unban local:5"), "done");
    let mut client = join_in(&mut server, &mut hosted);
    hosted.command("stop");
    assert!(hosted
        .stop_flag()
        .load(std::sync::atomic::Ordering::Relaxed));
    hosted.close(&server);
    for _ in 0..30 {
        client.frame(DT, &telemetry);
    }
    assert!(!client.is_connected());
}
