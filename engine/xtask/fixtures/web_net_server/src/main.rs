//! The browser net smoke's dedicated server (KERN-45, `xtask web-net`): a `DedicatedServerHost`
//! with an empty world, bound through `euc_server::bind_server_endpoint` so the session's
//! `net.trusted_gateways` names the gateway's relay source.
//!
//! ```text
//! web-net-server --gateway <relay source ip> [--addr 127.0.0.1:0] [--seconds 60]
//! ```
//!
//! It draws its key from the OS for each run and mints one connect token for its own address.
//! It prints, one line each on stdout:
//! - `web-net-server listening <addr>`;
//! - `web-net-server token <hex>`: the token, which `xtask web-net` hands to the page in the
//!   URL fragment and never logs (the key is never printed);
//! - `web-net-server connected peer=<addr> remote=<addr>` for each connection;
//! - `web-net-server disconnected`;
//! - `web-net-server counters connections_opened=<n> relay_frames=<n> relay_untrusted=<n>
//!   relay_malformed=<n> relay_peer_changed=<n> mtu_floor=<n>` when it stops: a second after its
//!   first connection closes, when its stdin closes (how `xtask web-net` stops it), or after
//!   `--seconds`.
//!
//! The protocol, channel layout and registry must equal the page's (`web_net`): a different one
//! is refused at the handshake.

use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use euc_ecs::{World, WorldDesc};
use euc_input::InputSchema;
use euc_kernel::{AppDesc, AppMode, SystemLoopClock};
use euc_netcode::{netcode_channels, NetcodeConfig, Prediction};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, StepMode};
use euc_reflect::settings::{Catalogue, ModuleSettings, SessionValues, SettingValue, Values};
use euc_replication::{replication_channels, NetClassDesc, ReplicationConfig, ReplicationRegistry};
use euc_server::{
    bind_server_endpoint, DedicatedServerDesc, DedicatedServerHost, ServerTelemetryDesc,
};
use euc_telemetry::{BuildId, EventRegistry, TelemetrySettings};
use euc_transport::{
    ChannelLayout, ClientId, ConnectToken, EndpointDesc, Key, NetClock, NetInstant, TokenMinter,
    TRANSPORT_SETTINGS, USER_DATA_BYTES,
};

/// The page's (`web_net`'s) protocol id.
const PROTOCOL: u64 = 0x4555_435f_4b34_3500;
const HZ: u32 = 60;
/// The token's life: servers refuse one that lives longer than `net.token_expiry_s` (30 s by
/// default), so `xtask web-net` reads it last, just before the page opens.
const TOKEN_LIFE_S: u64 = 30;

fn schema() -> InputSchema {
    InputSchema::new(&["jump"], &[("move_x", 8)]).expect("the schema")
}

fn layout() -> ChannelLayout {
    replication_channels(netcode_channels(ChannelLayout::builder(), &schema()))
        .build()
        .expect("the layout")
}

fn world() -> Result<(World, Arc<ReplicationRegistry>), String> {
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        tick_hz: HZ,
        ..PhysicsWorldDesc::default()
    })
    .with_step_mode(StepMode::Full)
    .install(&mut world)
    .map_err(|e| format!("physics: {e}"))?;
    let mut b = ReplicationRegistry::builder();
    b.register_class(NetClassDesc::new("pawn", 150.0))
        .map_err(|e| format!("registry: {e}"))?;
    let registry = Arc::new(b.finish(&mut world).map_err(|e| format!("registry: {e}"))?);
    Ok((world, registry))
}

/// The token as bytes, which the page's fixture reads back (`web_net::decode_token`).
fn encode_token(token: &ConnectToken) -> Vec<u8> {
    let p = &token.public;
    let mut out = Vec::new();
    out.extend_from_slice(&p.protocol_id.to_le_bytes());
    out.extend_from_slice(&p.created.to_le_bytes());
    out.extend_from_slice(&p.expires.to_le_bytes());
    out.extend_from_slice(&p.nonce);
    out.extend_from_slice(&p.timeout_s.to_le_bytes());
    out.extend_from_slice(&p.client_to_server_key.0);
    out.extend_from_slice(&p.server_to_client_key.0);
    out.push(p.server_addrs.len() as u8);
    for addr in &p.server_addrs {
        match addr {
            SocketAddr::V4(v4) => {
                out.extend_from_slice(&v4.ip().octets());
                out.extend_from_slice(&v4.port().to_le_bytes());
            }
            SocketAddr::V6(_) => unreachable!("the fixture binds IPv4 loopback"),
        }
    }
    out.extend_from_slice(&token.private_sealed[..]);
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct Args {
    addr: SocketAddr,
    gateway: String,
    seconds: u64,
}

fn parse() -> Result<Args, String> {
    let mut args = Args {
        addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        gateway: String::new(),
        seconds: 60,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--addr" => args.addr = value()?.parse().map_err(|e| format!("--addr: {e}"))?,
            "--gateway" => args.gateway = value()?,
            "--seconds" => {
                args.seconds = value()?.parse().map_err(|e| format!("--seconds: {e}"))?
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if args.gateway.is_empty() {
        return Err("--gateway <relay source ip> is required".into());
    }
    Ok(args)
}

fn session(gateway: &str) -> Result<SessionValues, String> {
    let catalogue = Catalogue::new(vec![
        ModuleSettings::from_ron(TRANSPORT_SETTINGS).map_err(|e| format!("settings: {e}"))?
    ]);
    let mut values = Values::new();
    values.set(
        "net.trusted_gateways".to_string(),
        SettingValue::Text(gateway.to_string()),
    );
    let mut session =
        SessionValues::from_values(&catalogue, &values).map_err(|e| format!("settings: {e:?}"))?;
    session.open();
    Ok(session)
}

#[allow(clippy::disallowed_methods)] // The fixture's real-time clock (`NetInstant::now`).
fn now_ns() -> u64 {
    NetInstant::now().as_micros().saturating_mul(1000)
}

fn run() -> Result<(), String> {
    let args = parse()?;
    // A key from the OS for this run only; it never leaves the process.
    let key = Key::random().map_err(|_| "no OS randomness for the key".to_string())?;
    let mut desc = EndpointDesc::server(PROTOCOL, layout(), key);
    desc.crypto.cookie_key =
        Some(Key::random().map_err(|_| "no OS randomness for the cookie key".to_string())?);
    let endpoint = bind_server_endpoint(desc, args.addr, &session(&args.gateway)?)
        .map_err(|e| format!("bind: {e}"))?;
    let addr = endpoint.local_addr();
    let mtu_floor = endpoint.config().mtu;
    let (world, registry) = world()?;
    let mut host = DedicatedServerHost::new(DedicatedServerDesc {
        app: AppDesc {
            mode: AppMode::Server,
            tick_rate: HZ,
            ..AppDesc::default()
        },
        jobs: None,
        endpoint,
        clock: NetClock::Wall,
        world,
        registry,
        replication: ReplicationConfig::default(),
        prediction: Prediction::new(),
        schema: schema(),
        netcode: NetcodeConfig::default(),
        local_seats: 0,
        telemetry: ServerTelemetryDesc {
            registry: EventRegistry::engine().map_err(|e| format!("telemetry: {e}"))?,
            settings: TelemetrySettings::default(),
            build: BuildId(0),
        },
    })
    .map_err(|e| format!("host: {e}"))?;
    let client = u64::from_le_bytes(
        Key::random().map_err(|_| "no OS randomness".to_string())?.0[..8]
            .try_into()
            .expect("8 bytes"),
    );
    let now_s = NetInstant::now().as_secs();
    let token = TokenMinter::new(PROTOCOL, key)
        .mint_random(
            ClientId(client),
            &[addr],
            now_s,
            TOKEN_LIFE_S,
            10,
            [0; USER_DATA_BYTES],
        )
        .map_err(|e| format!("token: {e}"))?;
    println!("web-net-server listening {addr}");
    println!("web-net-server token {}", hex(&encode_token(&token)));

    let endpoint = Arc::clone(host.endpoint());
    let start = now_ns();
    let limit = args.seconds.saturating_mul(1_000_000_000);
    let state = Arc::new(Mutex::new((0usize, None::<u64>)));
    let seen = Arc::clone(&state);
    let watch = Arc::clone(&endpoint);
    // Stdin closing stops the server, so its owner gets the counters line.
    let stdin_closed = Arc::new(AtomicBool::new(false));
    let closed = Arc::clone(&stdin_closed);
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        closed.store(true, Ordering::Relaxed);
    });
    let mut clock = SystemLoopClock::new(now_ns);
    host.run(
        &mut clock,
        || {
            let (_, closed_at) = *state.lock().unwrap_or_else(PoisonError::into_inner);
            let now = now_ns();
            now.saturating_sub(start) > limit
                || stdin_closed.load(Ordering::Relaxed)
                || closed_at.is_some_and(|at| now.saturating_sub(at) > 1_000_000_000)
        },
        |_| {
            let endpoint = watch.lock().unwrap_or_else(PoisonError::into_inner);
            let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
            let connected: Vec<_> = endpoint
                .connections()
                .filter(|c| c.is_connected())
                .map(|c| (c.peer_addr(), c.remote_addr()))
                .collect();
            if connected.len() > seen.0 {
                for (peer, remote) in &connected[seen.0..] {
                    println!("web-net-server connected peer={peer} remote={remote}");
                }
                seen.0 = connected.len();
            } else if seen.0 > 0 && connected.is_empty() && seen.1.is_none() {
                println!("web-net-server disconnected");
                seen.1 = Some(now_ns());
            }
        },
    )
    .map_err(|e| format!("run: {e}"))?;
    let c = endpoint
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .counters();
    println!(
        "web-net-server counters connections_opened={} relay_frames={} relay_untrusted={} \
         relay_malformed={} relay_peer_changed={} mtu_floor={mtu_floor}",
        c.connections_opened,
        c.relay_frames,
        c.relay_untrusted,
        c.relay_malformed,
        c.relay_peer_changed
    );
    println!("web-net-server endpoint {c:?}");
    host.shutdown();
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("web-net-server: {e}");
            ExitCode::FAILURE
        }
    }
}
