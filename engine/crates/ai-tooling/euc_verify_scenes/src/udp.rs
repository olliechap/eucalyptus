//! The host side of a networked session over UDP (MCP-23): a server and one child per client,
//! each an `eucalyptus-session` from [`crate::process`], over real UDP sockets on 127.0.0.1.
//! `euc_engine_mcp`'s `netsim_*` tools and the net soak both run their UDP sessions through it
//! (PR 2 layering addendum, L1).
//!
//! - **The protocol.** A child's first stdin line is a [`Start`]: `{"net_udp": {...}}`, with
//!   the role, the scene, the client count, the session's connect key (hex) and, for a client,
//!   its index, its link, its seed and the server's port: a `u16`, never an address or a host
//!   name. After it, each line is one call and each answer one line ([`crate::process`]).
//! - **The key.** [`UdpSession::open`] draws a 32-byte key from the OS for every session and
//!   writes it on the children's first stdin line only. No function of the host side takes or
//!   returns a key, and no error or answer carries it (L5).
//! - **Cleanup.** Every child is killed and reaped when the session drops, which covers close,
//!   a failed open (including its time limit) and a panic. A child whose stdin closes exits at
//!   once, so none outlives a killed host.

// Process control waits on wall time (deadlines, the open budget), never simulation time; the
// scene in `soak` stays under the lint.
#![allow(clippy::disallowed_methods)]
use std::time::{Duration, Instant};

use std::net::SocketAddr;

use euc_transport::{ConnectToken, ConnectTokenPublic, Key, PRIVATE_TOKEN_BYTES};
use serde_json::{json, Value};

use crate::process::{Child, Launcher, RecordLimits, WebGatewayArgs, WebLauncher};

/// The longest record line a UDP child may write (L6).
pub const MAX_RECORD_LINE_BYTES: usize = 256 * 1024;
/// Record lines one UDP child may write in its life (L6): a 10-minute soak's server writes about
/// 700 (its detector rows, 120 ticks a line, and its record), a client fewer than 50.
pub const MAX_RECORD_LINES: usize = 16_384;

fn record_limits() -> RecordLimits {
    RecordLimits {
        max_line_bytes: MAX_RECORD_LINE_BYTES,
        lines_left: MAX_RECORD_LINES,
    }
}

/// Bytes of the session key.
const KEY_BYTES: usize = 32;

/// The source address the WebTransport gateway relays a browser client's datagrams from in a
/// mixed session (VER-34), and the one gateway its server trusts (`net.trusted_gateways`).
pub const GATEWAY_SOURCE: std::net::Ipv4Addr = std::net::Ipv4Addr::new(127, 0, 0, 13);

/// What a child connects with: a native part's session key, or a browser client's connect
/// token (VER-34), minted by the host for that client alone, so the key never reaches a page.
#[derive(Clone)]
enum Credential {
    Key(Key),
    /// The token's bytes ([`token_bytes`]), as hex.
    Token(String),
}

/// A child's first line: the session it is part of and its role in it. It has no `Debug`, and
/// the key's own is redacted.
pub struct Start {
    pub role: Role,
    pub clients: usize,
    /// The scene's name, as `netsim_open` takes it.
    pub scene: String,
    /// The session's wall time; the child exits when it is up.
    pub wall_s: u64,
    /// For the server of a session with browser clients: the gateway it trusts
    /// ([`GATEWAY_SOURCE`]).
    pub gateway: Option<std::net::Ipv4Addr>,
    credential: Credential,
}

/// A child's role in its session.
#[derive(Clone, Debug, PartialEq)]
pub enum Role {
    Server,
    Client {
        index: usize,
        /// The server's port on 127.0.0.1.
        server_port: u16,
        /// The client's link, as `netsim_open` takes it.
        link: Value,
        seed: u64,
    },
}

impl Start {
    /// The line that starts this child.
    fn line(&self) -> Value {
        let mut line = json!({
            "role": match self.role { Role::Server => "server", Role::Client { .. } => "client" },
            "clients": self.clients,
            "scene": self.scene,
            "wall_s": self.wall_s,
        });
        match &self.credential {
            Credential::Key(key) => line["key"] = key_hex(key).into(),
            Credential::Token(token) => line["token"] = token.clone().into(),
        }
        if let Some(gateway) = self.gateway {
            line["gateway"] = gateway.to_string().into();
        }
        if let Role::Client {
            index,
            server_port,
            link,
            seed,
        } = &self.role
        {
            line["client"] = (*index).into();
            line["server_port"] = (*server_port).into();
            line["link"] = link.clone();
            line["seed"] = (*seed).into();
        }
        json!({ "net_udp": line })
    }

    /// Whether a child's first line asks for this mode.
    pub fn is_start(value: &Value) -> bool {
        value.get("net_udp").is_some()
    }

    /// Reads a child's first line, on the child's side. The errors name the field, never its
    /// value. `max_clients` bounds the client count.
    pub fn parse(value: &Value, max_clients: u64) -> Result<Self, String> {
        let start = &value["net_udp"];
        let bad = |field: &str| format!("the net_udp line's `{field}` is missing or out of range");
        let clients = start["clients"]
            .as_u64()
            .filter(|n| (1..=max_clients).contains(n))
            .ok_or_else(|| bad("clients"))? as usize;
        let scene = start["scene"].as_str().unwrap_or("course").to_string();
        let credential = match (start.get("key"), start.get("token")) {
            (Some(key), None) => Credential::Key(
                key.as_str()
                    .and_then(key_from_hex)
                    .ok_or_else(|| bad("key"))?,
            ),
            (None, Some(token)) => Credential::Token(
                token
                    .as_str()
                    .filter(|t| {
                        t.len() <= 2 * MAX_TOKEN_BYTES && t.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                    .ok_or_else(|| bad("token"))?
                    .to_string(),
            ),
            _ => return Err(bad("key")),
        };
        let gateway = match start.get("gateway") {
            None => None,
            Some(g) => Some(
                g.as_str()
                    .and_then(|g| g.parse::<std::net::Ipv4Addr>().ok())
                    .filter(|g| g.is_loopback())
                    .ok_or_else(|| bad("gateway"))?,
            ),
        };
        let wall_s = start["wall_s"]
            .as_u64()
            .filter(|s| (1..=86_400).contains(s))
            .ok_or_else(|| bad("wall_s"))?;
        let role = match start["role"].as_str() {
            Some("server") => Role::Server,
            Some("client") => {
                let index = start["client"]
                    .as_u64()
                    .filter(|&i| (i as usize) < clients)
                    .ok_or_else(|| bad("client"))? as usize;
                let server_port = start["server_port"]
                    .as_u64()
                    .and_then(|p| u16::try_from(p).ok())
                    .filter(|&p| p != 0)
                    .ok_or_else(|| bad("server_port"))?;
                let seed = start["seed"].as_u64().ok_or_else(|| bad("seed"))?;
                Role::Client {
                    index,
                    server_port,
                    link: start.get("link").cloned().unwrap_or(Value::Null),
                    seed,
                }
            }
            _ => return Err(bad("role")),
        };
        if matches!(credential, Credential::Token(_)) && role == Role::Server {
            return Err(bad("token"));
        }
        Ok(Self {
            role,
            clients,
            scene,
            wall_s,
            gateway,
            credential,
        })
    }

    /// The session's connect key, for the child side only: the child reads it from the first
    /// line its host wrote. No host-side function takes or returns a key; a host cannot choose
    /// one, because a `Start` is built only by [`Start::parse`] and only `UdpSession::open`
    /// writes the line (#446 review F2).
    ///
    /// `None` for a browser client's line, which carries its token instead.
    pub fn key(&self) -> Option<Key> {
        match &self.credential {
            Credential::Key(key) => Some(*key),
            Credential::Token(_) => None,
        }
    }

    /// A browser client's connect token (VER-34), as hex: `None` for a native child's line.
    pub fn token_hex(&self) -> Option<&str> {
        match &self.credential {
            Credential::Key(_) => None,
            Credential::Token(token) => Some(token),
        }
    }
}

/// The longest connect token a browser client's line carries, in bytes.
const MAX_TOKEN_BYTES: usize = 2048;

/// A connect token as bytes, for a browser client's start line (VER-34): the public part's
/// fields in order, little-endian, the server addresses (IPv4 only) and the sealed private part.
pub fn token_bytes(token: &ConnectToken) -> Option<Vec<u8>> {
    let p = &token.public;
    let mut out = Vec::new();
    out.extend_from_slice(&p.protocol_id.to_le_bytes());
    out.extend_from_slice(&p.created.to_le_bytes());
    out.extend_from_slice(&p.expires.to_le_bytes());
    out.extend_from_slice(&p.nonce);
    out.extend_from_slice(&p.timeout_s.to_le_bytes());
    out.extend_from_slice(&p.client_to_server_key.0);
    out.extend_from_slice(&p.server_to_client_key.0);
    out.push(u8::try_from(p.server_addrs.len()).ok()?);
    for addr in &p.server_addrs {
        let SocketAddr::V4(v4) = addr else {
            return None;
        };
        out.extend_from_slice(&v4.ip().octets());
        out.extend_from_slice(&v4.port().to_le_bytes());
    }
    out.extend_from_slice(&token.private_sealed[..]);
    (out.len() <= MAX_TOKEN_BYTES).then_some(out)
}

/// The token [`token_bytes`] wrote, or `None` for anything else.
pub fn token_from_bytes(bytes: &[u8]) -> Option<ConnectToken> {
    let mut at = 0;
    let mut take = |n: usize| {
        let s = bytes.get(at..at + n)?;
        at += n;
        Some(s)
    };
    let u64_of = |s: &[u8]| s.try_into().ok().map(u64::from_le_bytes);
    let protocol_id = u64_of(take(8)?)?;
    let created = u64_of(take(8)?)?;
    let expires = u64_of(take(8)?)?;
    let nonce: [u8; 24] = take(24)?.try_into().ok()?;
    let timeout_s = u16::from_le_bytes(take(2)?.try_into().ok()?);
    let c2s = Key(take(32)?.try_into().ok()?);
    let s2c = Key(take(32)?.try_into().ok()?);
    let count = take(1)?[0] as usize;
    let mut server_addrs = Vec::new();
    for _ in 0..count {
        let ip: [u8; 4] = take(4)?.try_into().ok()?;
        let port = u16::from_le_bytes(take(2)?.try_into().ok()?);
        server_addrs.push(SocketAddr::from((ip, port)));
    }
    let sealed: [u8; PRIVATE_TOKEN_BYTES] = take(PRIVATE_TOKEN_BYTES)?.try_into().ok()?;
    if at != bytes.len() {
        return None;
    }
    Some(ConnectToken {
        public: ConnectTokenPublic {
            protocol_id,
            created,
            expires,
            nonce,
            server_addrs,
            timeout_s,
            client_to_server_key: c2s,
            server_to_client_key: s2c,
        },
        private_sealed: Box::new(sealed),
    })
}

/// Bytes as lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hex as bytes; `None` for anything but pairs of ASCII hex digits.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// The session key, held only to look for it (VER-34). `Debug` never shows it.
pub struct KeyCheck(Key);

impl std::fmt::Debug for KeyCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeyCheck(..)")
    }
}

impl KeyCheck {
    /// Whether `bytes` hold the key: its raw bytes, or its hex in either case.
    pub fn holds(&self, bytes: &[u8]) -> bool {
        holds_key(&self.0, bytes)
    }
}

/// Whether `bytes` hold `key`: raw, or as hex in either case.
pub(crate) fn holds_key(key: &Key, bytes: &[u8]) -> bool {
    let lower = key_hex(key);
    let upper = lower.to_ascii_uppercase();
    [key.0.as_slice(), lower.as_bytes(), upper.as_bytes()]
        .iter()
        .any(|needle| bytes.windows(needle.len()).any(|w| w == *needle))
}

fn key_hex(key: &Key) -> String {
    key.0.iter().map(|b| format!("{b:02x}")).collect()
}

fn key_from_hex(text: &str) -> Option<Key> {
    if text.len() != KEY_BYTES * 2 {
        return None;
    }
    let mut key = [0u8; KEY_BYTES];
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(Key(key))
}

/// The most clients a UDP session takes (C17: with its server, 33 children).
pub const MAX_CLIENTS: usize = 32;
/// The longest wall time a UDP session takes, in seconds (a day, the MCP tools' own bound).
pub const MAX_WALL_S: u64 = 86_400;

/// What a UDP session gets: its time limits and each child's memory limit, from the host's own
/// configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct UdpConfig {
    /// Wall time the session gets to start: every client connected, synced, predicting its
    /// pawn and running its script.
    pub open_budget: Duration,
    /// Wall time one call waits for ticks.
    pub call_wait: Duration,
    pub memory_mb: u64,
    /// The session's wall time; every child exits when it is up.
    pub wall_s: u64,
}

/// What a UDP session is: its scene, its clients, their link and the seed of their links.
#[derive(Clone, Debug, PartialEq)]
pub struct UdpScene {
    pub scene: String,
    pub clients: usize,
    pub link: Value,
    pub seed: u64,
    /// Browser clients (VER-34): the last `count` of `clients` run in a browser page, each
    /// started by `launcher`, and reach the server through the WebTransport gateway.
    pub web: Option<WebClients>,
}

/// The browser clients of a mixed session (VER-34).
#[derive(Clone, Debug, PartialEq)]
pub struct WebClients {
    pub count: usize,
    pub launcher: WebLauncher,
}

impl UdpScene {
    /// Browser clients in the session.
    pub fn web_clients(&self) -> usize {
        self.web.as_ref().map_or(0, |web| web.count)
    }

    /// Whether client `index` runs in a browser: the last [`Self::web_clients`] do.
    pub fn is_web(&self, index: usize) -> bool {
        index >= self.clients.saturating_sub(self.web_clients())
    }
}

/// A side of a UDP session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Server,
    Client(usize),
}

impl Side {
    /// `server` or `client:<i>`.
    pub fn name(self) -> String {
        match self {
            Self::Server => "server".into(),
            Self::Client(i) => format!("client:{i}"),
        }
    }
}

/// Why a UDP session did not start, or a call on it failed.
#[derive(Clone, Debug, PartialEq)]
pub enum UdpError {
    /// The OS gave no random bytes for the session key.
    NoKey,
    /// A child did not start: why.
    Spawn(String),
    /// The session did not start: why.
    NotStarted(String),
    /// A child answered with an error: its answer line's `error` object.
    Answer(Value),
    /// The host was asked to stop while the session was opening (MCP-45).
    Stopped,
    /// A side of an open session is gone or was stopped: which, and why.
    Ended(String),
    /// The session was asked for something outside its bounds, so nothing was started (#446
    /// review F4): the field, and its bounds.
    OutOfBounds(&'static str),
    /// A child was built from another tree than its host (L4): the child's identity, and the
    /// host's.
    Identity { child: String, host: String },
    /// A call named a client the session does not have (#446 review, a note for 2b).
    NoSuchClient(usize),
}

impl std::error::Error for UdpError {}

impl std::fmt::Display for UdpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoKey => write!(f, "the OS gave no random bytes for the session key"),
            Self::Spawn(why) => write!(f, "{why}"),
            Self::NotStarted(why) => write!(f, "the UDP session did not start: {why}"),
            Self::Answer(err) => write!(f, "{}", err["message"].as_str().unwrap_or_default()),
            Self::Stopped => write!(f, "the host was asked to stop while the session opened"),
            Self::Ended(why) => write!(f, "its {why}"),
            Self::OutOfBounds(what) => write!(f, "the UDP session was not started: {what}"),
            Self::Identity { child, host } => write!(
                f,
                "a child built from {child} answered a host built from {host}: build both from one \
                 tree (xtask soak net builds eucalyptus-session first, then net-soak)"
            ),
            Self::NoSuchClient(i) => write!(f, "the session has no client {i}"),
        }
    }
}

/// Refuses a session outside its bounds before any key is drawn or child started (#446 F4):
/// the client cap holds for every host, not only where a schema checked it, and no wall time
/// can overflow an `Instant`.
fn check_bounds(config: &UdpConfig, scene: &UdpScene) -> Result<(), UdpError> {
    if !(1..=MAX_CLIENTS).contains(&scene.clients) {
        return Err(UdpError::OutOfBounds("clients must be 1 to 32"));
    }
    if scene.web_clients() > scene.clients {
        return Err(UdpError::OutOfBounds(
            "browser clients must be at most the clients",
        ));
    }
    if !(1..=MAX_WALL_S).contains(&config.wall_s) {
        return Err(UdpError::OutOfBounds("wall_s must be 1 to 86400"));
    }
    if config.open_budget.is_zero() || config.open_budget > Duration::from_secs(MAX_WALL_S) {
        return Err(UdpError::OutOfBounds(
            "the open budget must be over 0 s and at most a day",
        ));
    }
    if config.call_wait.is_zero() || config.call_wait > Duration::from_secs(MAX_WALL_S) {
        return Err(UdpError::OutOfBounds(
            "the call wait must be over 0 s and at most a day",
        ));
    }
    Ok(())
}

/// An answer line's value, or its error.
fn answer(line: Value) -> Result<Value, UdpError> {
    match line.get("error") {
        Some(err) => Err(UdpError::Answer(err.clone())),
        None => Ok(line["ok"].clone()),
    }
}

/// Refuses a child built from another tree than this host (L4): its first answer names its
/// build.
fn check_identity(opened: &Value) -> Result<(), UdpError> {
    let child = opened["build"].as_str().unwrap_or("none");
    if child == crate::BUILD_IDENTITY {
        Ok(())
    } else {
        Err(UdpError::Identity {
            child: child.to_string(),
            host: crate::BUILD_IDENTITY.to_string(),
        })
    }
}

/// The children of a session being opened: every one is killed if the open does not finish,
/// whether it returns an error or panics.
#[derive(Default)]
struct Opening(Vec<Child>);

impl Drop for Opening {
    fn drop(&mut self) {
        for child in &mut self.0 {
            child.kill();
        }
    }
}

/// An open UDP session: its server child and one child per client, killed and reaped when it
/// drops.
pub struct UdpSession {
    server: Child,
    clients: Vec<Child>,
    /// Which clients run in a browser (VER-34).
    web: Vec<bool>,
    /// The gateway the browser clients share (#1044 review C6).
    gateway: Option<crate::gateway::Gateway>,
    /// The session key, kept to check that no browser client's transcript holds it (VER-34).
    key: Key,
    port: u16,
    /// Record lines each child may still write: the server's, then each client's.
    records: Vec<RecordLimits>,
    deadline: Instant,
    memory_mb: u64,
    call_wait: Duration,
}

impl Drop for UdpSession {
    fn drop(&mut self) {
        self.server.kill();
        for child in &mut self.clients {
            child.kill();
        }
    }
}

/// Sends one call to each child, then waits for every answer, in order.
fn gather(
    children: &mut [Child],
    tool: &str,
    args: &Value,
    deadline: Instant,
    memory_mb: u64,
    stopped: &dyn Fn() -> bool,
) -> Vec<Result<Value, String>> {
    let line = json!({ "tool": tool, "args": args });
    let sent: Vec<Result<(), String>> = children.iter_mut().map(|c| c.send(&line)).collect();
    children
        .iter_mut()
        .zip(sent)
        .map(|(child, sent)| {
            sent?;
            child.receive_unless(deadline, memory_mb, stopped)
        })
        .collect()
}

impl UdpSession {
    /// Starts a session: the server, then every client, and waits until every client is
    /// connected, synced, predicting its pawn and running its script, within
    /// `config.open_budget`.
    pub fn open(
        launcher: &Launcher,
        config: &UdpConfig,
        scene: &UdpScene,
    ) -> Result<Self, UdpError> {
        Self::open_unless(launcher, config, scene, &|| false)
    }

    /// As [`UdpSession::open`], but gives up with [`UdpError::Stopped`], every child killed and
    /// reaped, once `stopped` says so: a host that is asked to stop must not first wait out a
    /// slow start (MCP-45).
    pub fn open_unless(
        launcher: &Launcher,
        config: &UdpConfig,
        scene: &UdpScene,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Self, UdpError> {
        Self::start(launcher, config, scene, stopped).map_err(|err| {
            if stopped() {
                UdpError::Stopped
            } else {
                err
            }
        })
    }

    fn start(
        launcher: &Launcher,
        config: &UdpConfig,
        scene: &UdpScene,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Self, UdpError> {
        check_bounds(config, scene)?;
        let deadline = Instant::now() + Duration::from_secs(config.wall_s);
        let by = (Instant::now() + config.open_budget).min(deadline);
        let memory_mb = config.memory_mb;
        let key = Key::random().map_err(|_| UdpError::NoKey)?;
        #[cfg(feature = "test-hooks")]
        test_hooks::record(&key);
        let failed = UdpError::NotStarted;
        let start = |role: Role, credential: Credential| Start {
            gateway: (role == Role::Server && scene.web_clients() > 0).then_some(GATEWAY_SOURCE),
            role,
            clients: scene.clients,
            scene: scene.scene.clone(),
            wall_s: config.wall_s,
            credential,
        };
        let mut opening = Opening::default();

        // The server first: its answer is the port the OS gave it.
        let mut server = Child::spawn(launcher, None, memory_mb).map_err(UdpError::Spawn)?;
        let sent = server.send(&start(Role::Server, Credential::Key(key)).line());
        opening.0.push(server);
        sent.map_err(failed)?;
        let opened = answer(
            opening.0[0]
                .receive_unless(by, memory_mb, stopped)
                .map_err(failed)?,
        )?;
        check_identity(&opened)?;
        let port = opened["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .filter(|&p| p != 0)
            .ok_or_else(|| failed("the server gave no port".into()))?;

        // The one gateway every browser client goes through (#1044 review C6), for each
        // browser client's page origin, on ports picked here for the children to serve on.
        let mut gateway = None;
        let mut page_ports = Vec::new();
        if let Some(web) = &scene.web
            && let Some(exe) = &web.launcher.gateway
        {
            for _ in 0..web.count {
                let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
                    .map_err(|e| failed(format!("no loopback port for a page: {e}")))?;
                page_ports.push(
                    listener
                        .local_addr()
                        .map_err(|e| failed(e.to_string()))?
                        .port(),
                );
            }
            let origins: Vec<String> = page_ports
                .iter()
                .map(|p| format!("http://127.0.0.1:{p}"))
                .collect();
            gateway = Some(crate::gateway::Gateway::start(exe, port, &origins).map_err(failed)?);
        }

        // Every client, then every answer.
        for index in 0..scene.clients {
            if stopped() {
                return Err(UdpError::Stopped);
            }
            let role = Role::Client {
                index,
                server_port: port,
                link: scene.link.clone(),
                seed: scene.seed,
            };
            let (mut child, credential) = match &scene.web {
                // A browser client gets a token minted here for it alone: the key stays on
                // this host and its native children.
                Some(web) if scene.is_web(index) => {
                    let token = euc_gameplay_net::harness::udp_token(
                        &key,
                        port,
                        index as u64 + 1,
                        euc_transport::NetInstant::now(),
                        0,
                    );
                    let token = token_bytes(&token)
                        .ok_or_else(|| failed("the connect token did not encode".into()))?;
                    (
                        Child::spawn_web(
                            &web.launcher,
                            index,
                            memory_mb,
                            gateway.as_ref().map(|g| WebGatewayArgs {
                                page_port: page_ports[index - (scene.clients - web.count)],
                                url: g.url.clone(),
                                hash: g.hash.clone(),
                            }),
                        )
                        .map_err(UdpError::Spawn)?,
                        Credential::Token(hex(&token)),
                    )
                }
                _ => (
                    Child::spawn(launcher, None, memory_mb).map_err(UdpError::Spawn)?,
                    Credential::Key(key),
                ),
            };
            let sent = child.send(&start(role, credential).line());
            opening.0.push(child);
            sent.map_err(failed)?;
        }
        for child in &mut opening.0[1..] {
            let opened = child
                .receive_unless(by, memory_mb, stopped)
                .map_err(failed)?;
            check_identity(&answer(opened)?)?;
        }

        // Until every client is connected, synced, predicting its pawn and running its script.
        loop {
            let statuses = gather(
                &mut opening.0[1..],
                "status",
                &json!({}),
                by,
                memory_mb,
                stopped,
            );
            let mut ready = true;
            for status in statuses {
                ready &= answer(status.map_err(failed)?)?["ready"] == true;
            }
            if ready {
                break;
            }
            if stopped() {
                return Err(UdpError::Stopped);
            }
            if Instant::now() >= by {
                return Err(failed(format!(
                    "not every client was connected, synced and predicting its pawn within \
                     {} s (mcp.netsim_udp_open_budget_s)",
                    config.open_budget.as_secs()
                )));
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        let mut children = std::mem::take(&mut opening.0).into_iter();
        let server = children.next().expect("the server");
        let clients: Vec<Child> = children.collect();
        Ok(Self {
            web: (0..clients.len()).map(|i| scene.is_web(i)).collect(),
            gateway,
            key,
            records: vec![record_limits(); clients.len() + 1],
            server,
            clients,
            port,
            deadline,
            memory_mb,
            call_wait: config.call_wait,
        })
    }

    /// The number of clients.
    pub fn clients(&self) -> usize {
        self.clients.len()
    }

    /// Wall time one call waits for ticks.
    pub fn call_wait(&self) -> Duration {
        self.call_wait
    }

    pub fn server_pid(&self) -> u32 {
        self.server.pid()
    }

    /// Stops the browser clients' gateway: its counters, from the line it prints as it stops,
    /// and everything it printed. `None` without one.
    pub fn stop_gateway(&mut self) -> Option<crate::gateway::Stopped> {
        let gateway = self.gateway.as_mut()?;
        let counters = gateway.stop();
        Some((counters, gateway.log()))
    }

    /// A check for the session key in what a browser client's page or a log could see
    /// (VER-34), usable after the session is closed.
    pub fn key_check(&self) -> KeyCheck {
        KeyCheck(self.key)
    }

    /// Whether client `index` runs in a browser (VER-34).
    pub fn is_web(&self, index: usize) -> bool {
        self.web.get(index).copied().unwrap_or(false)
    }

    pub fn client_pids(&self) -> Vec<u32> {
        self.clients.iter().map(Child::pid).collect()
    }

    /// Why the session is over without a call on it: its wall time passed or one of its
    /// children exited. `None` while it runs.
    pub fn ended(&mut self) -> Option<String> {
        if Instant::now() >= self.deadline {
            return Some("wall time passed".into());
        }
        if let Some(why) = self.server.exited() {
            return Some(format!("server {why}"));
        }
        self.clients
            .iter_mut()
            .enumerate()
            .find_map(|(i, child)| child.exited().map(|why| format!("client:{i} {why}")))
    }

    /// A deadline for one call: the call wait and a little to answer, within the session's
    /// wall time.
    fn call_deadline(&self) -> Instant {
        (Instant::now() + self.call_wait + Duration::from_secs(10)).min(self.deadline)
    }

    /// One call on one side: its answer's value. [`UdpError::Ended`] when that side is gone.
    pub fn ask(&mut self, side: Side, tool: &str, args: &Value) -> Result<Value, UdpError> {
        let (deadline, memory_mb) = (self.call_deadline(), self.memory_mb);
        let child = match side {
            Side::Server => &mut self.server,
            Side::Client(i) => self.clients.get_mut(i).ok_or(UdpError::NoSuchClient(i))?,
        };
        let line = child
            .call(tool, args, deadline, memory_mb)
            .map_err(|why| UdpError::Ended(format!("{} {why}", side.name())))?;
        answer(line)
    }

    /// One call on one side that answers with record lines first (L6): its answer's value
    /// and the records, within that child's [`MAX_RECORD_LINE_BYTES`] and
    /// [`MAX_RECORD_LINES`]. A child over either is stopped, and the session's side is gone.
    pub fn ask_records(
        &mut self,
        side: Side,
        tool: &str,
        args: &Value,
    ) -> Result<(Value, Vec<Value>), UdpError> {
        let (deadline, memory_mb) = (self.call_deadline(), self.memory_mb);
        let (child, limits) = match side {
            Side::Server => (&mut self.server, &mut self.records[0]),
            Side::Client(i) if i < self.clients.len() => {
                (&mut self.clients[i], &mut self.records[i + 1])
            }
            Side::Client(i) => return Err(UdpError::NoSuchClient(i)),
        };
        let ended = |why: String| UdpError::Ended(format!("{} {why}", side.name()));
        child
            .send(&json!({ "tool": tool, "args": args }))
            .map_err(ended)?;
        let (line, records) = child
            .receive_records(deadline, memory_mb, limits)
            .map_err(ended)?;
        #[cfg(feature = "test-hooks")]
        test_hooks::record_lines(&records);
        Ok((answer(line)?, records))
    }

    /// The server child's address, always on 127.0.0.1: for the net soak's flooder only
    /// (C19), which sends to nothing else. No MCP tool exposes it (C17).
    pub fn server_addr(&self) -> std::net::SocketAddr {
        std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, self.port))
    }

    /// One call on every client at once: each answer's value, in client order.
    pub fn ask_clients(&mut self, tool: &str, args: &Value) -> Vec<Result<Value, UdpError>> {
        let (deadline, memory_mb) = (self.call_deadline(), self.memory_mb);
        gather(&mut self.clients, tool, args, deadline, memory_mb, &|| {
            false
        })
        .into_iter()
        .enumerate()
        .map(|(i, line)| answer(line.map_err(|why| UdpError::Ended(format!("client:{i} {why}")))?))
        .collect()
    }
}

/// Tests only (`test-hooks`, MCP-23 #440 review F3): the session keys the OS gave, recorded as
/// they are drawn. Observing changes nothing on the path the key takes.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub mod test_hooks {
    use std::sync::Mutex;

    use euc_transport::Key;

    static KEYS: Mutex<Vec<Key>> = Mutex::new(Vec::new());

    pub(crate) fn record(key: &Key) {
        KEYS.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(*key);
    }

    static RECORD_LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// The record lines a session read, as text (the key test greps them, L7).
    pub(crate) fn record_lines(records: &[serde_json::Value]) {
        let mut lines = RECORD_LINES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        lines.extend(records.iter().map(serde_json::Value::to_string));
    }

    /// Every record line read in this process since the last call, oldest first.
    pub fn take_record_lines() -> Vec<String> {
        std::mem::take(
            &mut *RECORD_LINES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Every key drawn in this process since the last call, oldest first.
    pub fn take_session_keys() -> Vec<Key> {
        std::mem::take(
            &mut *KEYS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client_line() -> Value {
        Start {
            role: Role::Client {
                index: 1,
                server_port: 4000,
                link: json!({ "latency_ms": 50 }),
                seed: 7,
            },
            clients: 2,
            scene: "soak".into(),
            wall_s: 60,
            gateway: None,
            credential: Credential::Key(Key([7; KEY_BYTES])),
        }
        .line()
    }

    #[test]
    fn a_child_of_another_build_is_refused() {
        let ok = json!({ "role": "server", "port": 1, "build": crate::BUILD_IDENTITY });
        assert_eq!(check_identity(&ok), Ok(()));
        for other in [json!({ "build": "0123abcd" }), json!({ "role": "server" })] {
            let err = check_identity(&other).expect_err("refused");
            assert!(matches!(err, UdpError::Identity { .. }), "{err:?}");
        }
    }

    #[test]
    fn a_start_line_reads_back() {
        let line = client_line();
        assert!(Start::is_start(&line));
        let start = Start::parse(&line, 32).expect("parses");
        assert_eq!(start.key().unwrap().0, [7; KEY_BYTES]);
        assert!(start.token_hex().is_none());
        assert_eq!(start.scene, "soak");
        assert_eq!(
            start.role,
            Role::Client {
                index: 1,
                server_port: 4000,
                link: json!({ "latency_ms": 50 }),
                seed: 7,
            }
        );
    }

    #[test]
    fn a_bad_start_line_names_the_field_and_never_the_key() {
        let mut line = client_line();
        line["net_udp"]["server_port"] = 0.into();
        let err = Start::parse(&line, 32).err().expect("refused");
        assert!(err.contains("server_port"), "{err}");
        assert!(!err.contains(&"07".repeat(KEY_BYTES)), "{err}");
        let mut line = client_line();
        line["net_udp"]["key"] = "zz".into();
        let err = Start::parse(&line, 32).err().expect("refused");
        assert!(err.contains("`key`"), "{err}");
        assert!(Start::parse(&client_line(), 1).is_err(), "too many clients");
    }

    /// A browser client's line carries its token and no key, and the token reads back; a
    /// server's line names its gateway, and a token on a server's line is refused (VER-34).
    #[test]
    fn a_browser_clients_line_carries_a_token_and_never_the_key() {
        let key = Key([9; KEY_BYTES]);
        let token = euc_gameplay_net::harness::udp_token(
            &key,
            4000,
            2,
            euc_transport::NetInstant::from_secs(1_000),
            0,
        );
        let bytes = token_bytes(&token).expect("encodes");
        let back = token_from_bytes(&bytes).expect("decodes");
        assert_eq!(token_bytes(&back), Some(bytes.clone()));
        assert!(token_from_bytes(&bytes[1..]).is_none());
        let line = Start {
            role: Role::Client {
                index: 1,
                server_port: 4000,
                link: Value::Null,
                seed: 7,
            },
            clients: 2,
            scene: "soak".into(),
            wall_s: 60,
            gateway: None,
            credential: Credential::Token(hex(&bytes)),
        }
        .line();
        assert!(!line.to_string().contains(&key_hex(&key)));
        assert!(!holds_key(&key, line.to_string().as_bytes()));
        assert!(!holds_key(&key, &bytes));
        let mut leaky = b"page ".to_vec();
        leaky.extend(key_hex(&key).to_ascii_uppercase().bytes());
        assert!(holds_key(&key, &leaky));
        assert!(holds_key(&key, &[[1u8].as_slice(), &key.0, &[2]].concat()));
        let start = Start::parse(&line, 32).expect("parses");
        assert!(start.key().is_none());
        assert_eq!(unhex(start.token_hex().unwrap()), Some(bytes));

        let mut server = line.clone();
        server["net_udp"]["role"] = "server".into();
        assert!(Start::parse(&server, 32).is_err(), "a server needs the key");
        let mut server = client_line();
        server["net_udp"]["role"] = "server".into();
        server["net_udp"]["gateway"] = GATEWAY_SOURCE.to_string().into();
        let start = Start::parse(&server, 32).expect("parses");
        assert_eq!(start.gateway, Some(GATEWAY_SOURCE));
        server["net_udp"]["gateway"] = "10.0.0.1".into();
        assert!(Start::parse(&server, 32).is_err(), "only loopback gateways");
        assert_eq!(unhex("0g"), None);
        assert_eq!(unhex("+f"), None);
    }
}
