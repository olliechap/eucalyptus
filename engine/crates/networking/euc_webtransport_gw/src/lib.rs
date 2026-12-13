//! The WebTransport gateway (TRAN-35; reviews/tran35-crate-ruling.md).
//!
//! Browsers cannot send UDP, and no crate a dedicated server links may link an async runtime.
//! This process runs beside a dedicated server, terminates browsers' WebTransport sessions
//! (HTTP/3 over QUIC, through `wtransport`) and relays each session's datagrams to the server's
//! game port over loopback UDP. Each session has its own loopback port, and every datagram it
//! relays to the server starts with a relay frame naming the player's address
//! ([`euc_transport::relay`]), so the server's per-address defences key on the player, not on
//! the gateway. The server reads frames only from the addresses it lists in
//! `EndpointDesc::trusted_gateways`. Replies come back unframed to the session's port and go out
//! as the session's datagrams.
//!
//! The gateway is an opaque relay: it holds no connect-token key and no packet key, and it never
//! reads an MNP packet (reviews/tran35-relay-framing-ruling.md). Each session's socket is bound on
//! the gateway's own loopback address, which the server trusts, and connected to the server, so
//! only the server's datagrams reach the browser. A player's datagrams are held to a rate across
//! all their sessions, and a closed session's port stays held for a quarantine before another
//! session may get it. It sheds traffic before the TLS handshake (address validation by retry,
//! a per-address and a global rate, a per-address and a global session cap; an IPv6 source is
//! keyed by its /64, as the transport's limiter is) and after it (one deadline for the handshake
//! and the CONNECT request, the path, and an Origin allow list that refuses a request without
//! one). Its QUIC limits are set explicitly. TLS comes only from `euc_tls` (`quic`): a PEM pair in
//! a deployment, or a development certificate a browser pins by hash.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_transport::relay::{write_relay_frame, MAX_RELAY_FRAME};
use euc_transport::{Key, NetInstant, SourceLimiter};
use tokio::net::UdpSocket;
use wtransport::config::QuicTransportConfig;
use wtransport::endpoint::endpoint_side::Server;
use wtransport::endpoint::IncomingSession;
use wtransport::quinn::VarInt as QuicVarInt;
use wtransport::{Endpoint, ServerConfig, VarInt};

mod key_file;
pub use key_file::{KeyFile, MAX_KEY_FILE_BYTES};

/// The largest datagram the gateway relays either way: the transport's own ceiling.
pub const MAX_DATAGRAM: usize = euc_transport::wire::MAX_DATAGRAM;
/// The largest browser datagram the gateway relays: room for the largest frame, so the server's
/// IO threads never truncate one.
pub const MAX_BROWSER_DATAGRAM: usize = MAX_DATAGRAM - MAX_RELAY_FRAME;
/// Buckets in the per-address attempt limiter: a fixed table, as the transport's is.
const LIMITER_BUCKETS: usize = 1024;
/// Open files the gateway needs beyond its session ports: the QUIC socket, the runtime, logs,
/// the TLS files and the standard streams.
pub const FD_MARGIN: usize = 64;

/// What the gateway allows. The defaults are the transport settings' `net.gateway.*` defaults
/// (`transport.settings.ron`); a test holds them equal.
#[derive(Clone, Debug)]
pub struct GatewayConfig {
    /// The UDP address browsers reach (QUIC).
    pub bind: SocketAddr,
    /// The dedicated server's game port, on loopback in the server's network namespace.
    pub server: SocketAddr,
    /// The loopback address the sessions' sockets bind, which the server lists in
    /// `net.trusted_gateways`. On Linux an address of its own (`127.0.0.13`), so ordinary local
    /// traffic on `127.0.0.1` is not trusted; elsewhere it may need an alias, or `127.0.0.1`.
    pub relay_source: IpAddr,
    /// The only path sessions may open (`net.gateway.path`).
    pub path: String,
    /// Origins allowed to open a session, exactly as browsers send them
    /// (`net.gateway.origins`). A request with no Origin header is refused.
    pub origins: Vec<String>,
    /// Sessions open at once (`net.gateway.max_sessions`); also bounds the loopback ports.
    pub max_sessions: usize,
    /// Sessions open at once from one address or IPv6 /64 (`net.gateway.sessions_per_address`).
    pub sessions_per_address: usize,
    /// Session ports held at once, live and in quarantine (`net.gateway.max_ports`): each is an
    /// open file and a loopback port. At least `max_sessions`; the process's open-file limit
    /// must hold it and [`FD_MARGIN`] (PR #1013 review, R1).
    pub max_ports: usize,
    /// Session ports one address or /64 holds at once, live and in quarantine
    /// (`net.gateway.ports_per_address`), so churning sessions fills only its own share. At
    /// least `sessions_per_address`.
    pub ports_per_address: usize,
    /// New connection attempts a second from one address or /64, after address validation
    /// (`net.gateway.attempts_per_s`), and the burst allowed (`net.gateway.attempt_burst`).
    pub attempts_per_s: f64,
    pub attempt_burst: f64,
    /// New connection attempts a second from everyone (`net.gateway.global_attempts_per_s`).
    pub global_attempts_per_s: f64,
    /// One deadline for the QUIC and TLS handshake and the CONNECT request
    /// (`net.gateway.handshake_timeout_ms`).
    pub handshake_timeout: Duration,
    /// A session with no traffic this long is closed (`net.gateway.idle_timeout_ms`).
    pub idle_timeout: Duration,
    /// Datagram send and receive buffers per QUIC connection (`net.gateway.datagram_buffer_kb`).
    pub datagram_buffer_bytes: usize,
    /// Datagrams a second relayed to the server from one address or /64, across its sessions,
    /// with a tenth of a second's burst (`net.gateway.datagrams_per_s`).
    pub datagrams_per_s: f64,
    /// How long a closed session's port stays held (`net.gateway.port_quarantine_s`): at least
    /// the largest connection timeout the game's tokens carry, plus 5 s.
    pub port_quarantine: Duration,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from((Ipv6Addr::UNSPECIFIED, 4433)),
            server: SocketAddr::from((Ipv4Addr::LOCALHOST, 7777)),
            relay_source: IpAddr::V4(Ipv4Addr::new(127, 0, 0, 13)),
            path: "/play".into(),
            origins: Vec::new(),
            max_sessions: 256,
            sessions_per_address: 4,
            max_ports: 1024,
            ports_per_address: 16,
            attempts_per_s: 2.0,
            attempt_burst: 8.0,
            global_attempts_per_s: 200.0,
            handshake_timeout: Duration::from_millis(5_000),
            idle_timeout: Duration::from_millis(15_000),
            datagram_buffer_bytes: 256 * 1024,
            datagrams_per_s: 2000.0,
            port_quarantine: Duration::from_secs(125),
        }
    }
}

/// Why the gateway could not start.
#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    #[error("gateway config: {0}")]
    Config(String),
    #[error("gateway io: {0}")]
    Io(#[from] std::io::Error),
    #[error("gateway tls: {0}")]
    Tls(#[from] euc_tls::TlsError),
}

/// The gateway's counters.
#[derive(Debug, Default)]
pub struct GatewayStats {
    /// Attempts answered with a retry, so the address proves it can receive.
    pub retried: AtomicU64,
    /// Attempts refused over the per-address or global rate.
    pub refused_rate: AtomicU64,
    /// Attempts refused because the address or the gateway is at its session cap.
    pub refused_full: AtomicU64,
    /// Sessions whose handshake and CONNECT did not finish within the deadline.
    pub handshake_timeouts: AtomicU64,
    /// Handshakes or CONNECT requests that failed.
    pub handshake_failures: AtomicU64,
    /// Requests for another path.
    pub not_found: AtomicU64,
    /// Requests from an origin not on the list, or with none.
    pub forbidden_origin: AtomicU64,
    /// Sessions accepted and relaying.
    pub sessions_opened: AtomicU64,
    pub sessions_closed: AtomicU64,
    /// Datagrams relayed browser to server, and server to browser.
    pub datagrams_up: AtomicU64,
    pub datagrams_down: AtomicU64,
    /// Datagrams dropped: too large, or the session or socket refused them.
    pub datagrams_dropped: AtomicU64,
    /// Datagrams dropped over their address's rate.
    pub datagrams_shed: AtomicU64,
    /// Closed sessions' ports still held in quarantine.
    pub ports_quarantined: AtomicU64,
    /// Session ports charged against `max_ports`: live sessions' and quarantined ones.
    pub ports_held: AtomicU64,
}

/// A plain copy of [`GatewayStats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatsSnapshot {
    pub retried: u64,
    pub refused_rate: u64,
    pub refused_full: u64,
    pub handshake_timeouts: u64,
    pub handshake_failures: u64,
    pub not_found: u64,
    pub forbidden_origin: u64,
    pub sessions_opened: u64,
    pub sessions_closed: u64,
    pub datagrams_up: u64,
    pub datagrams_down: u64,
    pub datagrams_dropped: u64,
    pub datagrams_shed: u64,
    pub ports_quarantined: u64,
    pub ports_held: u64,
}

impl GatewayStats {
    pub fn snapshot(&self) -> StatsSnapshot {
        let r = |a: &AtomicU64| a.load(Ordering::Relaxed);
        StatsSnapshot {
            retried: r(&self.retried),
            refused_rate: r(&self.refused_rate),
            refused_full: r(&self.refused_full),
            handshake_timeouts: r(&self.handshake_timeouts),
            handshake_failures: r(&self.handshake_failures),
            not_found: r(&self.not_found),
            forbidden_origin: r(&self.forbidden_origin),
            sessions_opened: r(&self.sessions_opened),
            sessions_closed: r(&self.sessions_closed),
            datagrams_up: r(&self.datagrams_up),
            datagrams_down: r(&self.datagrams_down),
            datagrams_dropped: r(&self.datagrams_dropped),
            datagrams_shed: r(&self.datagrams_shed),
            ports_quarantined: r(&self.ports_quarantined),
            ports_held: r(&self.ports_held),
        }
    }
}

impl StatsSnapshot {
    /// The line the gateway prints when it shuts down (KERN-45): every counter as `name=value`,
    /// which `xtask web-net` reads.
    pub fn line(&self) -> String {
        format!(
            "euc-webtransport-gw stats: sessions_opened={} sessions_closed={} datagrams_up={} \
             datagrams_down={} datagrams_dropped={} datagrams_shed={} retried={} refused_rate={} \
             refused_full={} handshake_timeouts={} handshake_failures={} not_found={} \
             forbidden_origin={} ports_quarantined={} ports_held={}",
            self.sessions_opened,
            self.sessions_closed,
            self.datagrams_up,
            self.datagrams_down,
            self.datagrams_dropped,
            self.datagrams_shed,
            self.retried,
            self.refused_rate,
            self.refused_full,
            self.handshake_timeouts,
            self.handshake_failures,
            self.not_found,
            self.forbidden_origin,
            self.ports_quarantined,
            self.ports_held,
        )
    }
}

fn bump(a: &AtomicU64) {
    a.fetch_add(1, Ordering::Relaxed);
}

/// The address the gateway's limits key on: IPv4 whole, IPv6 by its /64, an IPv4-mapped IPv6
/// address as the IPv4 address it carries (as the transport's limiter does, TRAN-14).
pub fn address_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let mut b = v6.octets();
                b[8..].fill(0);
                IpAddr::V6(Ipv6Addr::from(b))
            }
        },
    }
}

/// What to do with a new connection attempt, decided before its TLS handshake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    /// Ask the address to prove it can receive first.
    Retry,
    /// Over a rate: drop it.
    RefuseRate,
    /// At a session cap: refuse it.
    RefuseFull,
    /// Go on to the handshake; a session slot is held for it.
    Admit,
}

/// The gateway's limits before the handshake, and its session slots.
pub struct Admissions {
    per_address: SourceLimiter,
    datagrams: SourceLimiter,
    global: SourceLimiter,
    sessions: BTreeMap<IpAddr, usize>,
    open: usize,
    max_sessions: usize,
    sessions_per_address: usize,
    /// Ports charged to each address, from admission until the port's quarantine ends.
    ports: BTreeMap<IpAddr, usize>,
    ports_held: usize,
    max_ports: usize,
    ports_per_address: usize,
}

impl Admissions {
    pub fn new(config: &GatewayConfig, key: Key) -> Self {
        Self {
            per_address: SourceLimiter::new(
                key,
                LIMITER_BUCKETS,
                config.attempts_per_s,
                config.attempt_burst,
            ),
            datagrams: SourceLimiter::new(
                Key::derive("euc webtransport gateway datagrams", &key.0),
                LIMITER_BUCKETS,
                config.datagrams_per_s,
                (config.datagrams_per_s / 10.0).max(1.0),
            ),
            // One bucket: every source shares it.
            global: SourceLimiter::new(
                Key::derive("euc webtransport gateway", b"global"),
                1,
                config.global_attempts_per_s,
                config.global_attempts_per_s.max(1.0),
            ),
            sessions: BTreeMap::new(),
            open: 0,
            max_sessions: config.max_sessions,
            sessions_per_address: config.sessions_per_address,
            ports: BTreeMap::new(),
            ports_held: 0,
            max_ports: config.max_ports,
            ports_per_address: config.ports_per_address,
        }
    }

    /// Decides an attempt from `from` at `now`. Rates are charged only once the address is
    /// validated, so a spoofed source costs a retry packet and nothing else. `Admit` holds a
    /// session slot until [`Self::release`] and a port until [`Self::release_port`]: the port
    /// stays charged to the address through its quarantine, so churning sessions fills only
    /// that address's share of ports (PR #1013 review, R1).
    pub fn admit(&mut self, from: IpAddr, validated: bool, now: NetInstant) -> Admission {
        if !validated {
            return Admission::Retry;
        }
        let key = address_key(from);
        if !self.global.allow(key, now) || !self.per_address.allow(key, now) {
            return Admission::RefuseRate;
        }
        let held = self.sessions.get(&key).copied().unwrap_or(0);
        let ports = self.ports.get(&key).copied().unwrap_or(0);
        if self.open >= self.max_sessions
            || held >= self.sessions_per_address
            || self.ports_held >= self.max_ports
            || ports >= self.ports_per_address
        {
            return Admission::RefuseFull;
        }
        self.sessions.insert(key, held + 1);
        self.open += 1;
        self.ports.insert(key, ports + 1);
        self.ports_held += 1;
        Admission::Admit
    }

    /// Gives back the port `admit` charged to `from`: when its quarantine ends, or when the
    /// session ended before it bound one.
    pub fn release_port(&mut self, from: IpAddr) {
        let key = address_key(from);
        if let Some(n) = self.ports.get_mut(&key) {
            *n -= 1;
            if *n == 0 {
                self.ports.remove(&key);
            }
            self.ports_held -= 1;
        }
    }

    /// Ports charged, live and in quarantine.
    pub fn ports_held(&self) -> usize {
        self.ports_held
    }

    /// Ports charged to `from`'s address.
    pub fn ports_of(&self, from: IpAddr) -> usize {
        self.ports.get(&address_key(from)).copied().unwrap_or(0)
    }

    /// Gives back the session slot `admit` held for `from`; its port stays charged.
    pub fn release(&mut self, from: IpAddr) {
        let key = address_key(from);
        if let Some(n) = self.sessions.get_mut(&key) {
            *n -= 1;
            if *n == 0 {
                self.sessions.remove(&key);
            }
            self.open -= 1;
        }
    }

    /// Whether a datagram from `from` at `now` is within its address's rate, across all its
    /// sessions.
    pub fn datagram(&mut self, from: IpAddr, now: NetInstant) -> bool {
        self.datagrams.allow(address_key(from), now)
    }

    /// Sessions holding a slot.
    pub fn open(&self) -> usize {
        self.open
    }
}

/// The port caps must hold the session caps: `max_ports` at least `max_sessions`, and
/// `ports_per_address` at least `sessions_per_address`.
pub fn check_port_caps(config: &GatewayConfig) -> Result<(), String> {
    if config.max_ports < config.max_sessions {
        return Err(format!(
            "max_ports ({}) is below max_sessions ({})",
            config.max_ports, config.max_sessions
        ));
    }
    if config.ports_per_address < config.sessions_per_address {
        return Err(format!(
            "ports_per_address ({}) is below sessions_per_address ({})",
            config.ports_per_address, config.sessions_per_address
        ));
    }
    Ok(())
}

/// Refuses an open-file limit that cannot hold `max_ports` session sockets and [`FD_MARGIN`]:
/// `limits` is the text of `/proc/self/limits`, whose "Max open files" soft limit is read. Text
/// without that line, or an unlimited limit, passes.
pub fn check_open_files(limits: &str, max_ports: usize) -> Result<(), String> {
    let Some(line) = limits.lines().find(|l| l.starts_with("Max open files")) else {
        return Ok(());
    };
    let soft = line
        .trim_start_matches("Max open files")
        .split_whitespace()
        .next()
        .unwrap_or("unlimited");
    let Ok(soft) = soft.parse::<usize>() else {
        return Ok(());
    };
    let need = max_ports + FD_MARGIN;
    if soft < need {
        return Err(format!(
            "the open-file limit ({soft}) cannot hold {max_ports} session ports and {FD_MARGIN} \
             more: raise it (ulimit -n {need}) or lower net.gateway.max_ports"
        ));
    }
    Ok(())
}

/// Why a session request is refused after the handshake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestCheck {
    Accept,
    NotFound,
    Forbidden,
}

/// The path must be the configured one and the Origin one of the configured origins; a request
/// without an Origin is refused (browsers always send one, so this stops other sites' pages).
pub fn check_request(config: &GatewayConfig, path: &str, origin: Option<&str>) -> RequestCheck {
    let path = path.split('?').next().unwrap_or(path);
    if path != config.path {
        return RequestCheck::NotFound;
    }
    match origin {
        Some(o) if config.origins.iter().any(|allowed| allowed == o) => RequestCheck::Accept,
        _ => RequestCheck::Forbidden,
    }
}

/// The QUIC limits, set explicitly rather than left to quinn's defaults.
fn transport_config(config: &GatewayConfig) -> Result<QuicTransportConfig, GatewayError> {
    let mut t = QuicTransportConfig::default();
    t.max_idle_timeout(Some(config.idle_timeout.try_into().map_err(|_| {
        GatewayError::Config("the idle timeout is too long".into())
    })?));
    // WebTransport over HTTP/3 needs the control and QPACK streams the peer opens (three
    // unidirectional) and one bidirectional CONNECT stream; the session itself uses only
    // datagrams, so a browser gets a few more of each and no more.
    t.max_concurrent_uni_streams(QuicVarInt::from_u32(8));
    t.max_concurrent_bidi_streams(QuicVarInt::from_u32(4));
    t.stream_receive_window(QuicVarInt::from_u32(64 * 1024));
    t.receive_window(QuicVarInt::from_u32(256 * 1024));
    t.send_window(256 * 1024);
    t.datagram_receive_buffer_size(Some(config.datagram_buffer_bytes));
    t.datagram_send_buffer_size(config.datagram_buffer_bytes);
    t.keep_alive_interval(None);
    Ok(t)
}

/// A running gateway's endpoint.
pub struct Gateway {
    endpoint: Endpoint<Server>,
    config: Arc<GatewayConfig>,
    admissions: Arc<Mutex<Admissions>>,
    stats: Arc<GatewayStats>,
    start: tokio::time::Instant,
}

impl Gateway {
    /// Binds the gateway with `tls` (from `euc_tls`, ALPN `h3`). Call inside a tokio runtime.
    pub fn bind(config: GatewayConfig, tls: &euc_tls::QuicServerTls) -> Result<Self, GatewayError> {
        if config.origins.is_empty() {
            return Err(GatewayError::Config(
                "no origin may open a session: list the game page's origins".into(),
            ));
        }
        if !config.path.starts_with('/') {
            return Err(GatewayError::Config("the path starts with '/'".into()));
        }
        check_port_caps(&config).map_err(GatewayError::Config)?;
        #[cfg(target_os = "linux")]
        if let Ok(limits) = std::fs::read_to_string("/proc/self/limits") {
            check_open_files(&limits, config.max_ports).map_err(GatewayError::Config)?;
        }
        // The relay leg is loopback only (ruling C1): the server trusts frames from no other
        // address, and the server sits in this namespace.
        let relay_source = euc_transport::relay::canonical_ip(config.relay_source);
        if !relay_source.is_loopback() || !config.server.ip().is_loopback() {
            return Err(GatewayError::Config(
                "the relay source and the server must be loopback addresses".into(),
            ));
        }
        if relay_source.is_ipv4() != config.server.is_ipv4() {
            return Err(GatewayError::Config(
                "the relay source and the server must be one address family".into(),
            ));
        }
        let server_config = Self::server_config(&config, tls)?;
        let endpoint = Endpoint::server(server_config)?;
        let key = Key::random().map_err(|e| GatewayError::Config(e.to_string()))?;
        Ok(Self {
            endpoint,
            admissions: Arc::new(Mutex::new(Admissions::new(&config, key))),
            config: Arc::new(config),
            stats: Arc::new(GatewayStats::default()),
            start: tokio::time::Instant::now(),
        })
    }

    fn server_config(
        config: &GatewayConfig,
        tls: &euc_tls::QuicServerTls,
    ) -> Result<ServerConfig, GatewayError> {
        Ok(ServerConfig::builder()
            .with_bind_address(config.bind)
            .with_custom_tls_and_transport(tls.rustls_server_config(), transport_config(config)?)
            .build())
    }

    /// Swaps the certificate for new sessions (rotation); open sessions keep theirs.
    pub fn reload_tls(&self, tls: &euc_tls::QuicServerTls) -> Result<(), GatewayError> {
        let server_config = Self::server_config(&self.config, tls)?;
        self.endpoint.reload_config(server_config, false)?;
        Ok(())
    }

    pub fn local_addr(&self) -> Result<SocketAddr, GatewayError> {
        Ok(self.endpoint.local_addr()?)
    }

    pub fn stats(&self) -> Arc<GatewayStats> {
        Arc::clone(&self.stats)
    }

    /// Session ports charged, live and in quarantine.
    pub fn ports_held(&self) -> usize {
        self.admissions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .ports_held()
    }

    fn now(&self) -> NetInstant {
        NetInstant::from_micros(self.start.elapsed().as_micros() as u64)
    }

    /// Accepts sessions until the endpoint closes.
    pub async fn run(self) {
        loop {
            let incoming = self.endpoint.accept().await;
            self.on_incoming(incoming);
        }
    }

    fn on_incoming(&self, incoming: IncomingSession) {
        let from = incoming.remote_address();
        let decision = {
            let mut admissions = self.admissions.lock().unwrap_or_else(|p| p.into_inner());
            let decision =
                admissions.admit(from.ip(), incoming.remote_address_validated(), self.now());
            let held = admissions.ports_held() as u64;
            self.stats.ports_held.store(held, Ordering::Relaxed);
            decision
        };
        match decision {
            Admission::Retry => {
                bump(&self.stats.retried);
                incoming.retry();
            }
            Admission::RefuseRate => {
                bump(&self.stats.refused_rate);
                incoming.ignore();
            }
            Admission::RefuseFull => {
                bump(&self.stats.refused_full);
                incoming.refuse();
            }
            Admission::Admit => {
                let relay = Relay {
                    config: Arc::clone(&self.config),
                    stats: Arc::clone(&self.stats),
                    admissions: Arc::clone(&self.admissions),
                    start: self.start,
                };
                tokio::spawn(async move {
                    let socket = session(incoming, from, &relay).await;
                    relay
                        .admissions
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .release(from.ip());
                    if let Some(socket) = socket {
                        quarantine(socket, &relay).await;
                    }
                    // The port stays charged to the address until its quarantine ends.
                    let mut admissions = relay.admissions.lock().unwrap_or_else(|p| p.into_inner());
                    admissions.release_port(from.ip());
                    let held = admissions.ports_held() as u64;
                    relay.stats.ports_held.store(held, Ordering::Relaxed);
                });
            }
        }
    }
}

/// What a session task shares with the gateway.
struct Relay {
    config: Arc<GatewayConfig>,
    stats: Arc<GatewayStats>,
    admissions: Arc<Mutex<Admissions>>,
    start: tokio::time::Instant,
}

impl Relay {
    fn within_rate(&self, from: IpAddr) -> bool {
        let now = NetInstant::from_micros(self.start.elapsed().as_micros() as u64);
        self.admissions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .datagram(from, now)
    }
}

/// A closed session's port stays bound, reads discarded, for the quarantine (ruling C6), so the
/// server's packets for the old connection never reach a new session on the same port.
async fn quarantine(socket: UdpSocket, relay: &Relay) {
    relay
        .stats
        .ports_quarantined
        .fetch_add(1, Ordering::Relaxed);
    let mut buf = [0u8; 64];
    let _ = tokio::time::timeout(relay.config.port_quarantine, async {
        while socket.recv(&mut buf).await.is_ok() {}
    })
    .await;
    drop(socket);
    relay
        .stats
        .ports_quarantined
        .fetch_sub(1, Ordering::Relaxed);
}

/// One session: the handshake and CONNECT under one deadline, the request's checks, then the
/// relay until either side ends. Returns the session's socket, for the quarantine, once it had
/// one.
async fn session(incoming: IncomingSession, from: SocketAddr, relay: &Relay) -> Option<UdpSocket> {
    let (config, stats) = (&*relay.config, &*relay.stats);
    let request = match tokio::time::timeout(config.handshake_timeout, async {
        let request = incoming.await?;
        match check_request(config, request.path(), request.origin()) {
            RequestCheck::NotFound => {
                bump(&stats.not_found);
                request.not_found().await;
                Ok(None)
            }
            RequestCheck::Forbidden => {
                bump(&stats.forbidden_origin);
                request.forbidden().await;
                Ok(None)
            }
            RequestCheck::Accept => request.accept().await.map(Some),
        }
    })
    .await
    {
        Err(_) => {
            bump(&stats.handshake_timeouts);
            return None;
        }
        Ok(Err(_)) => {
            bump(&stats.handshake_failures);
            return None;
        }
        Ok(Ok(None)) => return None,
        Ok(Ok(Some(connection))) => connection,
    };
    // The session's own port on the gateway's trusted loopback address, never the wildcard,
    // connected to the server's game address only (ruling C6).
    let local = SocketAddr::new(config.relay_source, 0);
    let socket = match UdpSocket::bind(local).await {
        Ok(s) => s,
        Err(_) => {
            request.close(VarInt::from_u32(0), b"gateway busy");
            return None;
        }
    };
    if socket.connect(config.server).await.is_err() {
        request.close(VarInt::from_u32(0), b"gateway busy");
        return Some(socket);
    }
    bump(&stats.sessions_opened);
    // The player's address as the gateway saw it when the session opened, in canonical form. A
    // QUIC migration later keeps it: the server keys the session on one player (ruling C5).
    let player = euc_transport::relay::canonical_addr(from);
    let up = async {
        let mut framed = vec![0u8; MAX_RELAY_FRAME + MAX_BROWSER_DATAGRAM];
        let n = write_relay_frame(player, &mut framed).unwrap_or(0);
        loop {
            let Ok(datagram) = request.receive_datagram().await else {
                return;
            };
            let payload = datagram.payload();
            if n == 0 || payload.is_empty() || payload.len() > MAX_BROWSER_DATAGRAM {
                bump(&stats.datagrams_dropped);
                continue;
            }
            if !relay.within_rate(player.ip()) {
                bump(&stats.datagrams_shed);
                continue;
            }
            framed[n..n + payload.len()].copy_from_slice(&payload);
            match socket.send(&framed[..n + payload.len()]).await {
                Ok(_) => bump(&stats.datagrams_up),
                Err(_) => bump(&stats.datagrams_dropped),
            }
        }
    };
    let down = async {
        let mut buf = vec![0u8; MAX_DATAGRAM + 1];
        loop {
            // A connected socket receives only the server's datagrams.
            let Ok(len) = socket.recv(&mut buf).await else {
                return;
            };
            if len == 0 || len > MAX_DATAGRAM {
                bump(&stats.datagrams_dropped);
                continue;
            }
            // Never framed: the browser gets the server's datagram as it was sent.
            match request.send_datagram(&buf[..len]) {
                Ok(()) => bump(&stats.datagrams_down),
                Err(_) => bump(&stats.datagrams_dropped),
            }
        }
    };
    tokio::select! {
        () = up => {}
        () = down => {}
    }
    request.close(VarInt::from_u32(0), b"");
    bump(&stats.sessions_closed);
    Some(socket)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn admissions(config: &GatewayConfig) -> Admissions {
        Admissions::new(config, Key::derive("test", b"limiter"))
    }

    #[test]
    fn an_unvalidated_address_is_retried_and_charged_nothing() {
        let config = GatewayConfig::default();
        let mut a = admissions(&config);
        let ip: IpAddr = "203.0.113.7".parse().unwrap();
        for _ in 0..1000 {
            assert_eq!(a.admit(ip, false, NetInstant::ZERO), Admission::Retry);
        }
        assert_eq!(a.admit(ip, true, NetInstant::ZERO), Admission::Admit);
    }

    #[test]
    fn one_address_is_held_to_its_rate_and_its_sessions() {
        let config = GatewayConfig {
            sessions_per_address: 2,
            ..GatewayConfig::default()
        };
        let mut a = admissions(&config);
        let ip: IpAddr = "203.0.113.7".parse().unwrap();
        let t = NetInstant::ZERO;
        assert_eq!(a.admit(ip, true, t), Admission::Admit);
        assert_eq!(a.admit(ip, true, t), Admission::Admit);
        assert_eq!(a.admit(ip, true, t), Admission::RefuseFull);
        a.release(ip);
        assert_eq!(a.admit(ip, true, t), Admission::Admit);
        // The burst of 8 is spent (4 charged above, 4 more here), then the rate holds.
        let mut refused = 0;
        for _ in 0..10 {
            if a.admit(ip, true, t) == Admission::RefuseRate {
                refused += 1;
            }
        }
        assert!(refused >= 6, "{refused}");
        // Another address is not affected.
        let other: IpAddr = "203.0.113.8".parse().unwrap();
        assert_eq!(a.admit(other, true, t), Admission::Admit);
        assert_eq!(a.open(), 3);
    }

    #[test]
    fn ipv6_is_keyed_by_its_64_and_mapped_ipv4_as_ipv4() {
        let config = GatewayConfig {
            sessions_per_address: 1,
            ..GatewayConfig::default()
        };
        let mut a = admissions(&config);
        let t = NetInstant::ZERO;
        let one: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        let same_64: IpAddr = "2001:db8:1:2:ffff::9".parse().unwrap();
        let other_64: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        assert_eq!(a.admit(one, true, t), Admission::Admit);
        assert_eq!(a.admit(same_64, true, t), Admission::RefuseFull);
        assert_eq!(a.admit(other_64, true, t), Admission::Admit);
        let v4: IpAddr = "198.51.100.9".parse().unwrap();
        let mapped: IpAddr = "::ffff:198.51.100.9".parse().unwrap();
        assert_eq!(address_key(mapped), v4);
        assert_eq!(a.admit(v4, true, t), Admission::Admit);
        assert_eq!(a.admit(mapped, true, t), Admission::RefuseFull);
        a.release(mapped);
        assert_eq!(a.admit(v4, true, t), Admission::Admit);
    }

    #[test]
    fn a_churning_address_fills_only_its_own_ports() {
        // PR #1013 review, R1: one address opening and closing sessions as fast as its rate
        // allows keeps every closed session's port in quarantine. It reaches its own port cap
        // and is refused alone; another address is still admitted; the global port cap refuses
        // everyone; a quarantine ending gives both counts back.
        let config = GatewayConfig {
            max_sessions: 8,
            max_ports: 10,
            ports_per_address: 4,
            sessions_per_address: 2,
            attempts_per_s: 1000.0,
            attempt_burst: 1000.0,
            global_attempts_per_s: 1000.0,
            ..GatewayConfig::default()
        };
        check_port_caps(&config).unwrap();
        let mut a = admissions(&config);
        let t = NetInstant::ZERO;
        let churner = IpAddr::from([203, 0, 113, 7]);
        let mut admitted = 0;
        for _ in 0..100 {
            if a.admit(churner, true, t) == Admission::Admit {
                admitted += 1;
                // The session ends at once; its port goes into quarantine.
                a.release(churner);
            }
        }
        assert_eq!(
            admitted, 4,
            "the churner holds its own share of ports and no more"
        );
        assert_eq!(a.ports_of(churner), 4);
        assert_eq!(a.open(), 0, "it holds no live session");
        assert_eq!(a.admit(churner, true, t), Admission::RefuseFull);
        let other = |i: u8| IpAddr::from([198, 51, 100, i]);
        assert_eq!(
            a.admit(other(1), true, t),
            Admission::Admit,
            "others still join"
        );
        // Fill the global cap of 10 from more addresses.
        for i in 2..=6 {
            assert_eq!(a.admit(other(i), true, t), Admission::Admit, "{i}");
        }
        assert_eq!(a.ports_held(), 10);
        assert_eq!(
            a.admit(other(7), true, t),
            Admission::RefuseFull,
            "the global port cap"
        );
        // One of the churner's quarantines ends: both counts come back.
        a.release_port(churner);
        assert_eq!((a.ports_held(), a.ports_of(churner)), (9, 3));
        assert_eq!(a.admit(other(7), true, t), Admission::Admit);
        assert_eq!(
            a.admit(churner, true, t),
            Admission::RefuseFull,
            "the global cap again"
        );
    }

    #[test]
    fn port_caps_must_hold_the_session_caps_and_fit_the_open_file_limit() {
        let c = GatewayConfig::default();
        assert!(check_port_caps(&GatewayConfig {
            max_ports: 255,
            ..c.clone()
        })
        .is_err());
        assert!(check_port_caps(&GatewayConfig {
            ports_per_address: 3,
            ..c.clone()
        })
        .is_err());
        let limits = |soft: &str| {
            format!(
                "Limit                     Soft Limit           Hard Limit           Units\n\
                 Max cpu time              unlimited            unlimited            seconds\n\
                 Max open files            {soft}                 524288               files\n"
            )
        };
        let err = check_open_files(&limits("1024"), 1024).unwrap_err();
        assert!(err.contains("ulimit -n 1088"), "{err}");
        check_open_files(&limits("1088"), 1024).unwrap();
        check_open_files(&limits("unlimited"), 1024).unwrap();
        check_open_files("no such line", 1024).unwrap();
    }

    #[test]
    fn the_gateway_cap_and_the_global_rate_hold() {
        let config = GatewayConfig {
            max_sessions: 3,
            global_attempts_per_s: 5.0,
            ..GatewayConfig::default()
        };
        let mut a = admissions(&config);
        let t = NetInstant::ZERO;
        let ip = |i: u8| IpAddr::from([203, 0, 113, i]);
        assert_eq!(a.admit(ip(1), true, t), Admission::Admit);
        assert_eq!(a.admit(ip(2), true, t), Admission::Admit);
        assert_eq!(a.admit(ip(3), true, t), Admission::Admit);
        assert_eq!(a.admit(ip(4), true, t), Admission::RefuseFull);
        assert_eq!(a.admit(ip(5), true, t), Admission::RefuseFull);
        // Five attempts spent the global burst of five.
        assert_eq!(a.admit(ip(6), true, t), Admission::RefuseRate);
        a.release(ip(1));
        let later = NetInstant::from_millis(1_000);
        assert_eq!(a.admit(ip(6), true, later), Admission::Admit);
    }

    #[test]
    fn one_address_is_held_to_its_datagram_rate_across_sessions() {
        let config = GatewayConfig {
            datagrams_per_s: 100.0,
            ..GatewayConfig::default()
        };
        let mut a = admissions(&config);
        let t = NetInstant::ZERO;
        let one: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        let same_64: IpAddr = "2001:db8:1:2::2".parse().unwrap();
        // A tenth of a second's burst: 10, shared by the /64.
        let passed = (0..20)
            .filter(|i| a.datagram(if i % 2 == 0 { one } else { same_64 }, t))
            .count();
        assert_eq!(passed, 10);
        assert!(a.datagram("2001:db8:1:3::1".parse().unwrap(), t));
        assert!(a.datagram(one, NetInstant::from_millis(20)));
    }

    /// The built-in values are the settings' defaults (`transport.settings.ron`).
    #[test]
    fn the_defaults_are_the_settings_defaults() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../docs/game-engine/modules/networking/transport.settings.ron"
        );
        let ron = std::fs::read_to_string(path).unwrap();
        let default_of = |key: &str| -> String {
            let at = ron
                .find(&format!("key: \"{key}\""))
                .unwrap_or_else(|| panic!("{key}"));
            let rest = &ron[at..];
            let d = rest.find("default: ").unwrap() + "default: ".len();
            let end = rest[d..].find(",\n").unwrap();
            rest[d..d + end].trim_matches('"').to_string()
        };
        let c = GatewayConfig::default();
        assert_eq!(default_of("net.gateway.path"), c.path);
        assert_eq!(default_of("net.gateway.origins"), c.origins.join(", "));
        let int = |k: &str| default_of(k).parse::<u64>().unwrap();
        assert_eq!(int("net.gateway.max_sessions"), c.max_sessions as u64);
        assert_eq!(
            int("net.gateway.sessions_per_address"),
            c.sessions_per_address as u64
        );
        assert_eq!(int("net.gateway.max_ports"), c.max_ports as u64);
        assert_eq!(
            int("net.gateway.ports_per_address"),
            c.ports_per_address as u64
        );
        check_port_caps(&c).unwrap();
        assert_eq!(
            default_of("net.gateway.attempts_per_s")
                .parse::<f64>()
                .unwrap(),
            c.attempts_per_s
        );
        assert_eq!(int("net.gateway.attempt_burst") as f64, c.attempt_burst);
        assert_eq!(
            int("net.gateway.global_attempts_per_s") as f64,
            c.global_attempts_per_s
        );
        assert_eq!(int("net.gateway.datagrams_per_s") as f64, c.datagrams_per_s);
        assert_eq!(
            int("net.gateway.handshake_timeout_ms"),
            c.handshake_timeout.as_millis() as u64
        );
        assert_eq!(
            int("net.gateway.idle_timeout_ms"),
            c.idle_timeout.as_millis() as u64
        );
        assert_eq!(
            int("net.gateway.datagram_buffer_kb") * 1024,
            c.datagram_buffer_bytes as u64
        );
        assert_eq!(
            int("net.gateway.port_quarantine_s"),
            c.port_quarantine.as_secs()
        );
        // At least the largest connection timeout a token may carry, plus 5 s.
        let max_timeout = ron.find("key: \"net.timeout_s\"").map(|at| {
            let rest = &ron[at..];
            let m = rest.find("max: ").unwrap() + 5;
            rest[m..m + rest[m..].find(')').unwrap()]
                .parse::<u64>()
                .unwrap()
        });
        assert!(c.port_quarantine.as_secs() >= max_timeout.unwrap() + 5);
    }

    #[test]
    fn requests_need_the_path_and_a_listed_origin() {
        let config = GatewayConfig {
            origins: vec!["https://play.example".into()],
            ..GatewayConfig::default()
        };
        let ok = Some("https://play.example");
        assert_eq!(check_request(&config, "/play", ok), RequestCheck::Accept);
        assert_eq!(
            check_request(&config, "/play?x=1", ok),
            RequestCheck::Accept
        );
        assert_eq!(check_request(&config, "/other", ok), RequestCheck::NotFound);
        assert_eq!(check_request(&config, "/play/", ok), RequestCheck::NotFound);
        assert_eq!(
            check_request(&config, "/play", Some("https://evil.example")),
            RequestCheck::Forbidden
        );
        assert_eq!(
            check_request(&config, "/play", Some("https://play.example.evil")),
            RequestCheck::Forbidden
        );
        assert_eq!(
            check_request(&config, "/play", None),
            RequestCheck::Forbidden
        );
    }
}
