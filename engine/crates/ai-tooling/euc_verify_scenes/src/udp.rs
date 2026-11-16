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

use euc_transport::Key;
use serde_json::{json, Value};

use crate::process::{Child, Launcher, RecordLimits};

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

/// A child's first line: the session it is part of and its role in it. It has no `Debug`, and
/// the key's own is redacted.
pub struct Start {
    pub role: Role,
    pub clients: usize,
    /// The scene's name, as `netsim_open` takes it.
    pub scene: String,
    /// The session's wall time; the child exits when it is up.
    pub wall_s: u64,
    key: Key,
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
            "key": key_hex(&self.key),
            "wall_s": self.wall_s,
        });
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
        let key = start["key"]
            .as_str()
            .and_then(key_from_hex)
            .ok_or_else(|| bad("key"))?;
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
        Ok(Self {
            role,
            clients,
            scene,
            wall_s,
            key,
        })
    }

    /// The session's connect key, for the child side only: the child reads it from the first
    /// line its host wrote. No host-side function takes or returns a key; a host cannot choose
    /// one, because a `Start` is built only by [`Start::parse`] and only `UdpSession::open`
    /// writes the line (#446 review F2).
    pub fn key(&self) -> Key {
        self.key
    }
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
) -> Vec<Result<Value, String>> {
    let line = json!({ "tool": tool, "args": args });
    let sent: Vec<Result<(), String>> = children.iter_mut().map(|c| c.send(&line)).collect();
    children
        .iter_mut()
        .zip(sent)
        .map(|(child, sent)| {
            sent?;
            child.receive(deadline, memory_mb)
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
        check_bounds(config, scene)?;
        let deadline = Instant::now() + Duration::from_secs(config.wall_s);
        let by = (Instant::now() + config.open_budget).min(deadline);
        let memory_mb = config.memory_mb;
        let key = Key::random().map_err(|_| UdpError::NoKey)?;
        #[cfg(feature = "test-hooks")]
        test_hooks::record(&key);
        let failed = UdpError::NotStarted;
        let start = |role: Role| Start {
            role,
            clients: scene.clients,
            scene: scene.scene.clone(),
            wall_s: config.wall_s,
            key,
        };
        let mut opening = Opening::default();

        // The server first: its answer is the port the OS gave it.
        let mut server = Child::spawn(launcher, None, memory_mb).map_err(UdpError::Spawn)?;
        let sent = server.send(&start(Role::Server).line());
        opening.0.push(server);
        sent.map_err(failed)?;
        let opened = answer(opening.0[0].receive(by, memory_mb).map_err(failed)?)?;
        check_identity(&opened)?;
        let port = opened["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .filter(|&p| p != 0)
            .ok_or_else(|| failed("the server gave no port".into()))?;

        // Every client, then every answer.
        for index in 0..scene.clients {
            let mut child = Child::spawn(launcher, None, memory_mb).map_err(UdpError::Spawn)?;
            let sent = child.send(
                &start(Role::Client {
                    index,
                    server_port: port,
                    link: scene.link.clone(),
                    seed: scene.seed,
                })
                .line(),
            );
            opening.0.push(child);
            sent.map_err(failed)?;
        }
        for child in &mut opening.0[1..] {
            check_identity(&answer(child.receive(by, memory_mb).map_err(failed)?)?)?;
        }

        // Until every client is connected, synced, predicting its pawn and running its script.
        loop {
            let statuses = gather(&mut opening.0[1..], "status", &json!({}), by, memory_mb);
            let mut ready = true;
            for status in statuses {
                ready &= answer(status.map_err(failed)?)?["ready"] == true;
            }
            if ready {
                break;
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
        gather(&mut self.clients, tool, args, deadline, memory_mb)
            .into_iter()
            .enumerate()
            .map(|(i, line)| {
                answer(line.map_err(|why| UdpError::Ended(format!("client:{i} {why}")))?)
            })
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
            key: Key([7; KEY_BYTES]),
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
        assert_eq!(start.key().0, [7; KEY_BYTES]);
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
}
