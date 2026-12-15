//! KERN-38: the dedicated-server host in its own crate, on the kernel's server tick loop
//! (KERN-10) with a manual clock and transport's in-memory loopback. The host and a client loop
//! together are `euc_client/tests/net_hosts.rs`. The key is a fixed test value derived from a
//! string, for the loopback link only.

use std::net::SocketAddr;

use euc_ecs::{World, WorldDesc};
use euc_input::InputSchema;
use euc_kernel::{AppDesc, AppMode, ManualLoopClock};
use euc_netcode::{netcode_channels, NetcodeConfig, Prediction};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, StepMode};
use euc_replication::{replication_channels, NetClassDesc, ReplicationConfig, ReplicationRegistry};
use euc_server::{
    DedicatedServerDesc, DedicatedServerHost, ServerTelemetryDesc, SERVER_SCHEDULE,
    SERVER_TELEMETRY,
};
use euc_telemetry::{BuildId, Consent, EventRegistry, SessionId, TelemetrySettings};
use euc_transport::{
    ChannelLayout, Endpoint, EndpointDesc, Key, LoopbackNet, NetClock, NetInstant,
};

const PROTOCOL: u64 = 0x4555_435f_4b33_3800;
const START: NetInstant = NetInstant::from_secs(1_000);
const SERVER_PORT: u16 = 44_380;
const HZ: u32 = 60;
const SEATS: usize = 2;

fn schema() -> InputSchema {
    InputSchema::new(&["jump"], &[("move_x", 8)]).unwrap()
}

fn layout() -> ChannelLayout {
    replication_channels(netcode_channels(ChannelLayout::builder(), &schema()))
        .build()
        .unwrap()
}

fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

fn server(net: &LoopbackNet) -> DedicatedServerHost {
    let mut desc = EndpointDesc::server(
        PROTOCOL,
        layout(),
        Key::derive("euc server tests", b"server"),
    );
    desc.crypto.cookie_key = Some(Key::derive("cookie", b"kern-38"));
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        tick_hz: HZ,
        ..PhysicsWorldDesc::default()
    })
    .with_step_mode(StepMode::Full)
    .install(&mut world)
    .unwrap();
    let mut b = ReplicationRegistry::builder();
    b.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
    let registry = std::sync::Arc::new(b.finish(&mut world).unwrap());
    DedicatedServerHost::new(DedicatedServerDesc {
        app: AppDesc {
            mode: AppMode::Test,
            tick_rate: HZ,
            ..AppDesc::default()
        },
        jobs: None,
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
            settings: TelemetrySettings {
                consent: Consent::Full,
                upload: true,
                perf_hz: 1,
                ..TelemetrySettings::default()
            },
            build: Some(BuildId(0xb1)),
        },
    })
    .unwrap()
}

/// The server host on the kernel's server tick loop (KERN-10) with a manual clock: each tick
/// steps the telemetry after the poll, so the first tick's `net.server` is kept.
#[test]
fn the_server_host_runs_on_the_server_tick_loop() {
    let net = LoopbackNet::new();
    let mut server = server(&net);
    let callbacks: Vec<&str> = server
        .app()
        .frame_loop()
        .callbacks()
        .map(|(_, name)| name)
        .collect();
    assert!(callbacks.contains(&SERVER_TELEMETRY), "{callbacks:?}");
    assert!(callbacks.contains(&SERVER_SCHEDULE), "{callbacks:?}");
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
