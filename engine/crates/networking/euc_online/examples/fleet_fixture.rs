//! `fleet_fixture`: the smallest dedicated server a local Agones fleet runs (ONLN-05's cluster
//! test, reviews/onln05-expansion-review.md R5.4). It is not a game.
//!
//! ```text
//! fleet_fixture --token-key <file> [--port 7777] [--protocol-id <u64>] [--unjoined-limit-s 60]
//!               [--gateway <relay source ip>]
//! ```
//!
//! `--gateway` trusts that loopback address as a WebTransport gateway's relay source
//! (`net.trusted_gateways`, TRAN-43): the gateway container in the same pod relays browser
//! players to the game port. Without it the server takes UDP players only. Each admitted player
//! is logged with the connection's source (`remote`, the relay source for a relayed player) and
//! its player address (`peer`), and the endpoint's relay counters are logged when it stops:
//! `fleet_fixture: counters connections_opened=<n> relay_frames=<n> relay_untrusted=<n>
//! relay_malformed=<n> relay_peer_changed=<n>`.
//!
//! It does what a game's server does with [`euc_online::agones`] and nothing more: the
//! [`FleetAgent`] says `Ready`, waits to be allocated and hands over the session's join key from
//! the allocation's annotations; the server then binds its UDP port, naming the address clients
//! reach it on (the node's address and the fleet's host port) as the one connect tokens must
//! name, and admits only connections whose join token is for that session. When the one
//! admitted player leaves, the session has ended and the server asks the sidecar to shut it
//! down. It is never `Ready` again.
//!
//! `--token-key` is transport's connect-token key, 32 raw bytes read under
//! [`read_key_file`]'s rules (no symlink, no group or other bits). The server never sees the
//! master join key. It makes no name lookup and no TLS call, links only `euc_online`'s and
//! `euc_transport`'s normal dependencies, and is built static for a `FROM scratch` image
//! (`euc_online_svc/cluster/up.sh`).
//!
//! The channel layout is [`layout`]'s; the cluster test's player declares the same one.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use euc_online::agones::{fleet_agent, sdk_port, AgentEvent, SDK_PORT_ENV, TOKEN_PATH};
use euc_online::join::read_key_file;
use euc_online::JoinGate;
use euc_transport::{
    Channel, ChannelLayout, Endpoint, EndpointDesc, Key, NetInstant, TransportEvents,
};

/// The protocol id the cluster test uses when `--protocol-id` is not given.
const DEFAULT_PROTOCOL: u64 = 0x4555_435f_464c_4545;
/// How often the loop runs.
const TICK: Duration = Duration::from_millis(10);
/// How often the driver thread looks for a queued sidecar call.
const DRIVE_EVERY: Duration = Duration::from_millis(20);
/// How long the server keeps polling after it asked to be shut down, so the call is made.
const SHUTDOWN_GRACE_MS: u64 = 5_000;

/// The fixture's channels: one ordered reliable channel.
fn layout() -> ChannelLayout {
    ChannelLayout::builder()
        .channel("events", Channel::Reliable { ordered: true }, 6)
        .build()
        .expect("a fixed layout")
}

struct Args {
    token_key: PathBuf,
    port: u16,
    protocol_id: u64,
    unjoined_limit_s: u64,
    gateways: Vec<std::net::IpAddr>,
}

fn args() -> Result<Args, String> {
    let mut token_key = None;
    let mut out = Args {
        token_key: PathBuf::new(),
        port: 7777,
        protocol_id: DEFAULT_PROTOCOL,
        unjoined_limit_s: 60,
        gateways: Vec::new(),
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--token-key" => token_key = Some(PathBuf::from(value("--token-key")?)),
            "--port" => {
                out.port = value("--port")?
                    .parse()
                    .map_err(|e| format!("--port: {e}"))?
            }
            "--protocol-id" => {
                out.protocol_id = value("--protocol-id")?
                    .parse()
                    .map_err(|e| format!("--protocol-id: {e}"))?
            }
            "--unjoined-limit-s" => {
                out.unjoined_limit_s = value("--unjoined-limit-s")?
                    .parse()
                    .map_err(|e| format!("--unjoined-limit-s: {e}"))?
            }
            "--gateway" => {
                out.gateways = euc_transport::relay::parse_trusted_gateways(&value("--gateway")?)
                    .map_err(|e| format!("--gateway: {e}"))?
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    out.token_key = token_key.ok_or("--token-key is required")?;
    Ok(out)
}

/// The server's time in milliseconds: the IO edge's wall clock, as transport's is.
fn now_ms() -> u64 {
    NetInstant::now().as_micros() / 1_000
}

/// The session's endpoint and gate, once the server is allocated.
struct Session {
    endpoint: Endpoint,
    gate: JoinGate,
    events: TransportEvents,
    joined: usize,
}

fn run() -> Result<(), String> {
    let args = args()?;
    let token_key = Key(read_key_file(&args.token_key).map_err(|e| e.to_string())?);
    let sdk = sdk_port(std::env::var(SDK_PORT_ENV).ok().as_deref()).map_err(|e| e.to_string())?;
    let (mut agent, mut driver) = fleet_agent(sdk, Path::new(TOKEN_PATH), args.unjoined_limit_s);
    // The sidecar calls block for up to a second each; they never run on the loop's thread.
    std::thread::Builder::new()
        .name("fleet-agent".into())
        .spawn(move || loop {
            driver.drive();
            std::thread::sleep(DRIVE_EVERY);
        })
        .map_err(|e| format!("the agent's thread: {e}"))?;
    println!("fleet_fixture: started; the agent checks for a credential and says Ready");
    let mut session: Option<Session> = None;
    let mut stopping_since: Option<u64> = None;
    loop {
        let now = now_ms();
        match agent.poll(now) {
            AgentEvent::Idle => {}
            AgentEvent::Allocated(key) => {
                let public = agent
                    .public_addr()
                    .ok_or("the allocated game server has no address and port")?;
                let mut desc = EndpointDesc::server(args.protocol_id, layout(), token_key);
                desc.public_addrs = vec![public];
                desc.trusted_gateways = args.gateways.clone();
                let bind = SocketAddr::from((Ipv4Addr::UNSPECIFIED, args.port));
                let endpoint =
                    Endpoint::bind_udp(desc, bind).map_err(|e| format!("{bind}: {e}"))?;
                // The session id is not secret; the key is never printed.
                println!(
                    "fleet_fixture: allocated to session {:032x}; players reach it on {public}",
                    key.session().0
                );
                session = Some(Session {
                    endpoint,
                    gate: JoinGate::new(key.session(), key),
                    events: TransportEvents::default(),
                    joined: 0,
                });
            }
            AgentEvent::Shutdown => {
                println!("fleet_fixture: shutting down");
                stopping_since.get_or_insert(now);
            }
            AgentEvent::Failed(err) => println!("fleet_fixture: the agent failed: {err}"),
        }
        if let Some(s) = session.as_mut() {
            let at = NetInstant::from_millis(now);
            s.endpoint
                .poll(at, &mut s.events)
                .map_err(|e| format!("poll: {e}"))?;
            let report = s
                .gate
                .admit_events(&mut s.endpoint, &mut s.events, at.as_secs());
            if report.refused_total() > 0 {
                println!(
                    "fleet_fixture: refused {} connections",
                    report.refused_total()
                );
            }
            for id in &s.events.connected {
                s.joined += 1;
                agent.admitted();
                match s.endpoint.connection(*id) {
                    Some(c) => println!(
                        "fleet_fixture: admitted a player peer={} remote={}",
                        c.peer_addr(),
                        c.remote_addr()
                    ),
                    None => println!("fleet_fixture: admitted a player"),
                }
            }
            if s.joined > 0
                && !s.events.disconnected.is_empty()
                && s.endpoint.connected_count() == 0
            {
                println!("fleet_fixture: the last player left; the session has ended");
                agent.session_ended();
            }
            s.endpoint.flush(at).map_err(|e| format!("flush: {e}"))?;
        }
        if stopping_since.is_some_and(|at| now >= at + SHUTDOWN_GRACE_MS) {
            if let Some(s) = &session {
                let c = s.endpoint.counters();
                println!(
                    "fleet_fixture: counters connections_opened={} relay_frames={} \
                     relay_untrusted={} relay_malformed={} relay_peer_changed={}",
                    c.connections_opened,
                    c.relay_frames,
                    c.relay_untrusted,
                    c.relay_malformed,
                    c.relay_peer_changed
                );
            }
            return Ok(());
        }
        std::thread::sleep(TICK);
    }
}

fn main() {
    if let Err(err) = run() {
        eprintln!("fleet_fixture: {err}");
        std::process::exit(1);
    }
}
