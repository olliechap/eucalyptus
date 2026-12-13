//! The dedicated server's side of an Agones fleet (ONLN-05, item 3): the local SDK sidecar's
//! REST API through [`crate::http1`], and a [`FleetAgent`] the server's loop polls.
//!
//! **Shape** (the ONLN-11 owner pattern). [`FleetAgent`] is the front: the server's loop calls
//! [`FleetAgent::poll`] each tick with the time, and it never blocks and reads no clock. Each
//! sidecar call runs in [`AgentDriver::drive`] on a `Background` kernel job, one at a time, with
//! a deadline of [`CALL_DEADLINE`]: a sidecar that hangs or refuses holds that job, never the
//! server's tick (ruling R9).
//!
//! **One session per server life** (ruling R1.4). The agent checks that no Kubernetes credential
//! is readable (R1.5), says `Ready` once, keeps the server healthy, and polls `GET /gameserver`
//! until the server is `Allocated`. It then reads the session and its join key from the three
//! annotations, strictly, and hands the key to the server once. It never says `Ready` again.
//! When the session ends, or when no connection was admitted within the allocation timeout plus
//! the token expiry of `Allocated` (R3.4), it asks the sidecar to shut the server down.
//!
//! **Secrets.** The join key is read only into a [`SessionJoinKey`]. No error, log line or
//! `Debug` output carries it or quotes a sidecar reply; [`AgentError`]'s texts are fixed.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::http1::{request_head, Event, ResponseReader};
use crate::join::{SessionJoinKey, JOIN_KEY_BYTES};
use crate::SessionId;

use zeroize::Zeroize;

/// The sidecar's REST port when `AGONES_SDK_HTTP_PORT` is not set.
pub const DEFAULT_SDK_PORT: u16 = 9358;
/// The environment variable Agones sets to the sidecar's REST port.
pub const SDK_PORT_ENV: &str = "AGONES_SDK_HTTP_PORT";
/// Where Kubernetes mounts a service-account token; the game server must not find one.
pub const TOKEN_PATH: &str = "/var/run/secrets/kubernetes.io/serviceaccount/token";
/// How long one sidecar call may take.
pub const CALL_DEADLINE: Duration = Duration::from_secs(1);
/// How often the agent tells the sidecar the server is healthy, in milliseconds.
pub const HEALTH_EVERY_MS: u64 = 2_000;
/// How often the agent asks for the game server while it waits to be allocated.
pub const WATCH_EVERY_MS: u64 = 500;
/// How long the agent waits after a failed call before it tries that call again.
pub const RETRY_MS: u64 = 1_000;
/// The largest sidecar reply read.
pub const MAX_REPLY_BYTES: usize = 64 * 1024;

/// The annotation names, as the services write them.
pub const SESSION_ANNOTATION: &str = "eucalyptus.dev/session";
pub const JOIN_KEY_ID_ANNOTATION: &str = "eucalyptus.dev/join-key-id";
pub const JOIN_KEY_ANNOTATION: &str = "eucalyptus.dev/join-key";

/// Why the agent stopped. The texts are fixed and quote nothing it read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AgentError {
    /// A Kubernetes service-account token is readable: the server refuses to be `Ready`.
    #[error("a service-account token is readable in the game server; refusing to report Ready")]
    CredentialPresent,
    /// `AGONES_SDK_HTTP_PORT` is not a port.
    #[error("AGONES_SDK_HTTP_PORT is not a port")]
    BadPort,
    /// The allocated game server's annotations are missing or malformed.
    #[error("the allocation's session annotations are missing or malformed")]
    BadAnnotations,
    /// The sidecar's reply could not be read.
    #[error("the sidecar's reply could not be read")]
    Malformed,
    /// The sidecar could not be reached, refused the call, or did not answer in time.
    #[error("the sidecar call failed")]
    CallFailed,
}

/// The sidecar's port from `AGONES_SDK_HTTP_PORT`'s value: [`DEFAULT_SDK_PORT`] when unset, a
/// `u16` otherwise. The host is always `127.0.0.1`; none is taken from the environment (R2.4).
pub fn sdk_port(value: Option<&str>) -> Result<u16, AgentError> {
    match value {
        None => Ok(DEFAULT_SDK_PORT),
        Some(v) => v
            .parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .ok_or(AgentError::BadPort),
    }
}

/// What the game server is, as `GET /gameserver` says.
#[derive(Debug)]
pub enum GameServerState {
    /// Allocated, with its session's key read from the annotations (`None` when they are
    /// missing or malformed, so the gate gets no key and admits nobody) and the address clients
    /// reach it on, from `status.address` and the first of `status.ports` (`None` when either is
    /// missing or not an IP literal and a port).
    Allocated(Option<SessionJoinKey>, Option<SocketAddr>),
    /// Any other state, known or not: not allocated (R3.6).
    NotAllocated,
}

/// Lowercase hex of exactly `N` bytes.
fn strict_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let bytes = text.as_bytes();
    if bytes.len() != 2 * N {
        return None;
    }
    let nibble = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = nibble(bytes[2 * i])? << 4 | nibble(bytes[2 * i + 1])?;
    }
    Some(out)
}

/// A decimal `u8` with no sign, no leading zero and no space.
fn strict_u8(text: &str) -> Option<u8> {
    if text.is_empty() || text.len() > 3 || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// The session's key from the three annotations, strictly (R1.1): 32 lowercase hex characters
/// for the session, a decimal `u8` key id, 64 lowercase hex characters for the key. Built only
/// through [`SessionJoinKey::from_bytes`].
pub fn key_from_annotations(
    session: Option<&str>,
    key_id: Option<&str>,
    key: Option<&str>,
) -> Option<SessionJoinKey> {
    let session = strict_hex::<16>(session?)?;
    let key_id = strict_u8(key_id?)?;
    let mut key = strict_hex::<JOIN_KEY_BYTES>(key?)?;
    let built = SessionJoinKey::from_bytes(key_id, SessionId(u128::from_be_bytes(session)), key);
    // The parsed copy (ONLN-20).
    key.zeroize();
    Some(built)
}

/// Wipes every string a parsed reply holds (ONLN-20): the join key's annotation is one of
/// them. Keys are names, never secrets, and are left as they are.
pub(crate) fn wipe_json(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => {
            #[cfg(test)]
            crate::join::wipe_hook::wiping("json", text.as_bytes());
            text.zeroize();
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(wipe_json),
        serde_json::Value::Object(map) => map.values_mut().for_each(wipe_json),
        _ => {}
    }
}

/// Reads `GET /gameserver`'s reply: only `status.state` and the three annotations under
/// `object_meta` (or `objectMeta`). Never panics; an unknown state is not allocated.
pub fn read_game_server(body: &[u8]) -> Result<GameServerState, AgentError> {
    let mut value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| AgentError::Malformed)?;
    let read = game_server_state(&value);
    wipe_json(&mut value);
    read
}

fn game_server_state(value: &serde_json::Value) -> Result<GameServerState, AgentError> {
    let state = value
        .get("status")
        .and_then(|s| s.get("state"))
        .and_then(|s| s.as_str());
    if state != Some("Allocated") {
        return Ok(GameServerState::NotAllocated);
    }
    let notes = value
        .get("object_meta")
        .or_else(|| value.get("objectMeta"))
        .and_then(|m| m.get("annotations"));
    let note = |name: &str| notes.and_then(|n| n.get(name)).and_then(|v| v.as_str());
    Ok(GameServerState::Allocated(
        key_from_annotations(
            note(SESSION_ANNOTATION),
            note(JOIN_KEY_ID_ANNOTATION),
            note(JOIN_KEY_ANNOTATION),
        ),
        public_endpoint(value),
    ))
}

/// The name of the game server's own port. With more than one port (the gateway's beside it,
/// TRAN-43), the port is found by this name, never taken as the first.
pub const GAME_PORT: &str = "game";

/// The name of the WebTransport gateway's port beside it (TRAN-43), never the game's.
pub const GATEWAY_PORT: &str = "gateway";

/// `status.address`, an IP literal with no lookup, and the port named [`GAME_PORT`], or the only
/// port when there is one.
fn public_endpoint(value: &serde_json::Value) -> Option<SocketAddr> {
    let status = value.get("status")?;
    let ip: std::net::IpAddr = status.get("address")?.as_str()?.parse().ok()?;
    let ports = status.get("ports")?.as_array()?;
    let game = match ports
        .iter()
        .find(|p| p.get("name").and_then(|n| n.as_str()) == Some(GAME_PORT))
    {
        Some(game) => game,
        // One port is the game's, unless it is the gateway's (as the services read it).
        None if ports.len() == 1
            && ports[0].get("name").and_then(|n| n.as_str()) != Some(GATEWAY_PORT) =>
        {
            &ports[0]
        }
        None => return None,
    };
    let port = game.get("port")?.as_u64()?;
    let port = u16::try_from(port).ok().filter(|p| *p != 0)?;
    Some(SocketAddr::new(ip, port))
}

/// A sidecar call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SidecarCall {
    CheckCredential,
    Ready,
    Health,
    Watch,
    Shutdown,
}

/// A finished call's outcome.
#[derive(Debug)]
enum Outcome {
    Done,
    GameServer(GameServerState),
    Failed(AgentError),
}

/// Where the agent is in the server's one life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Checking,
    MarkingReady,
    WaitingForAllocation,
    Allocated { at_ms: u64 },
    ShuttingDown,
    Stopped,
}

/// What the server's loop learns from one [`FleetAgent::poll`].
#[derive(Debug)]
pub enum AgentEvent {
    /// Nothing new.
    Idle,
    /// The server is allocated: here is its session's key, handed over once.
    Allocated(SessionJoinKey),
    /// The server should stop: its session ended, nobody joined in time, or the agent failed.
    Shutdown,
    /// The agent failed and gave the server no key; the server should stop.
    Failed(AgentError),
}

/// The front and the driver's shared state.
#[derive(Debug)]
struct Shared {
    /// The call the driver should make next, and whether it is running.
    queued: Option<SidecarCall>,
    running: bool,
    outcome: Option<(SidecarCall, Outcome)>,
}

/// The front the server's loop owns. See the module docs.
pub struct FleetAgent {
    shared: Arc<Mutex<Shared>>,
    phase: Phase,
    next_health_ms: u64,
    next_watch_ms: u64,
    retry_at_ms: u64,
    admitted: bool,
    end_requested: bool,
    /// `online.allocation_timeout_s` plus `net.token_expiry_s`, in milliseconds.
    unjoined_limit_ms: u64,
    /// Where clients reach this server, once it is allocated.
    public: Option<SocketAddr>,
    events: std::collections::VecDeque<AgentEvent>,
}

impl std::fmt::Debug for FleetAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FleetAgent")
            .field("phase", &self.phase)
            .finish_non_exhaustive()
    }
}

/// Makes the sidecar calls; run [`AgentDriver::drive`] on a `Background` job, one at a time.
pub struct AgentDriver {
    shared: Arc<Mutex<Shared>>,
    sidecar: SocketAddr,
    token_path: PathBuf,
}

impl std::fmt::Debug for AgentDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentDriver")
            .field("sidecar", &self.sidecar)
            .finish_non_exhaustive()
    }
}

/// An agent for the sidecar on `127.0.0.1:port`, which checks `token_path` ([`TOKEN_PATH`] in a
/// real server) for a credential. `unjoined_limit_s`: `online.allocation_timeout_s` plus
/// `net.token_expiry_s`, after which an allocated server nobody joined shuts down.
pub fn fleet_agent(
    port: u16,
    token_path: &Path,
    unjoined_limit_s: u64,
) -> (FleetAgent, AgentDriver) {
    let shared = Arc::new(Mutex::new(Shared {
        queued: Some(SidecarCall::CheckCredential),
        running: false,
        outcome: None,
    }));
    (
        FleetAgent {
            shared: shared.clone(),
            phase: Phase::Checking,
            next_health_ms: 0,
            next_watch_ms: 0,
            retry_at_ms: 0,
            admitted: false,
            end_requested: false,
            unjoined_limit_ms: unjoined_limit_s.saturating_mul(1000),
            public: None,
            events: Default::default(),
        },
        AgentDriver {
            shared,
            sidecar: SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            token_path: token_path.to_path_buf(),
        },
    )
}

impl FleetAgent {
    /// Whether a driver job should run now: a call is queued and none is running.
    pub fn wants_drive(&self) -> bool {
        self.shared
            .lock()
            .map(|s| s.queued.is_some() && !s.running)
            .unwrap_or(false)
    }

    /// The address clients reach this server on (the node's address and the fleet's host port),
    /// known once [`AgentEvent::Allocated`] was handed over: the address connect tokens name,
    /// for the endpoint's `public_addrs`.
    pub fn public_addr(&self) -> Option<SocketAddr> {
        self.public
    }

    /// The server admitted a connection with a valid join token.
    pub fn admitted(&mut self) {
        self.admitted = true;
    }

    /// The server's session ended: the server shuts down and is never reused.
    pub fn session_ended(&mut self) {
        self.end_requested = true;
    }

    /// Advances the agent at `now_ms`, the server's own time. Never blocks.
    pub fn poll(&mut self, now_ms: u64) -> AgentEvent {
        let finished =
            self.shared
                .lock()
                .ok()
                .and_then(|mut s| if s.running { None } else { s.outcome.take() });
        if let Some((call, outcome)) = finished {
            self.finish(call, outcome, now_ms);
        }
        self.schedule(now_ms);
        self.events.pop_front().unwrap_or(AgentEvent::Idle)
    }

    fn fail(&mut self, err: AgentError) {
        self.events.push_back(AgentEvent::Failed(err));
        self.phase = Phase::ShuttingDown;
        self.events.push_back(AgentEvent::Shutdown);
    }

    fn finish(&mut self, call: SidecarCall, outcome: Outcome, now_ms: u64) {
        match (call, outcome) {
            (SidecarCall::CheckCredential, Outcome::Failed(err)) => self.fail(err),
            (SidecarCall::CheckCredential, _) => self.phase = Phase::MarkingReady,
            (SidecarCall::Ready, Outcome::Done) => {
                if self.phase == Phase::MarkingReady {
                    self.phase = Phase::WaitingForAllocation;
                }
            }
            (SidecarCall::Watch, Outcome::GameServer(GameServerState::Allocated(key, public))) => {
                if self.phase != Phase::WaitingForAllocation {
                    return;
                }
                match key {
                    Some(key) => {
                        self.phase = Phase::Allocated { at_ms: now_ms };
                        self.public = public;
                        self.events.push_back(AgentEvent::Allocated(key));
                    }
                    None => self.fail(AgentError::BadAnnotations),
                }
            }
            (SidecarCall::Shutdown, Outcome::Done) => self.phase = Phase::Stopped,
            (_, Outcome::Failed(_)) => self.retry_at_ms = now_ms + RETRY_MS,
            _ => {}
        }
    }

    /// Queues the next call, if none is queued or running.
    fn schedule(&mut self, now_ms: u64) {
        if let Phase::Allocated { at_ms } = self.phase {
            let unjoined = !self.admitted && now_ms >= at_ms.saturating_add(self.unjoined_limit_ms);
            if self.end_requested || unjoined {
                self.phase = Phase::ShuttingDown;
                self.events.push_back(AgentEvent::Shutdown);
            }
        }
        if self.end_requested
            && matches!(
                self.phase,
                Phase::WaitingForAllocation | Phase::MarkingReady
            )
        {
            self.phase = Phase::ShuttingDown;
            self.events.push_back(AgentEvent::Shutdown);
        }
        let Ok(mut shared) = self.shared.lock() else {
            return;
        };
        if shared.queued.is_some() || shared.running || now_ms < self.retry_at_ms {
            return;
        }
        let health_due = now_ms >= self.next_health_ms;
        let call = match self.phase {
            Phase::Checking | Phase::Stopped => None,
            Phase::MarkingReady => Some(SidecarCall::Ready),
            Phase::ShuttingDown => Some(SidecarCall::Shutdown),
            Phase::WaitingForAllocation if health_due => Some(SidecarCall::Health),
            Phase::WaitingForAllocation if now_ms >= self.next_watch_ms => {
                self.next_watch_ms = now_ms + WATCH_EVERY_MS;
                Some(SidecarCall::Watch)
            }
            Phase::Allocated { .. } if health_due => Some(SidecarCall::Health),
            _ => None,
        };
        if call == Some(SidecarCall::Health) {
            self.next_health_ms = now_ms + HEALTH_EVERY_MS;
        }
        shared.queued = call;
    }
}

impl AgentDriver {
    /// Makes the queued call, if any, bounded by [`CALL_DEADLINE`]. May block for that long;
    /// run it on a `Background` job.
    pub fn drive(&mut self) {
        let call = {
            let Ok(mut shared) = self.shared.lock() else {
                return;
            };
            if shared.running {
                return;
            }
            let Some(call) = shared.queued.take() else {
                return;
            };
            shared.running = true;
            call
        };
        let outcome = self.call(call);
        if let Ok(mut shared) = self.shared.lock() {
            shared.running = false;
            shared.outcome = Some((call, outcome));
        }
    }

    fn call(&self, call: SidecarCall) -> Outcome {
        let result = match call {
            SidecarCall::CheckCredential => {
                return match std::fs::File::open(&self.token_path) {
                    Ok(_) => Outcome::Failed(AgentError::CredentialPresent),
                    Err(_) => Outcome::Done,
                };
            }
            SidecarCall::Ready => self.request("POST", "/ready", b"{}"),
            SidecarCall::Health => self.request("POST", "/health", b"{}"),
            SidecarCall::Shutdown => self.request("POST", "/shutdown", b"{}"),
            SidecarCall::Watch => self.request("GET", "/gameserver", b""),
        };
        match (call, result) {
            (SidecarCall::Watch, Ok(mut body)) => {
                let read = read_game_server(&body);
                // The reply holds the session's key in its annotations (ONLN-20).
                #[cfg(test)]
                crate::join::wipe_hook::wiping("reply", &body);
                body.zeroize();
                match read {
                    Ok(state) => Outcome::GameServer(state),
                    Err(err) => Outcome::Failed(err),
                }
            }
            (_, Ok(mut body)) => {
                body.zeroize();
                Outcome::Done
            }
            (_, Err(err)) => Outcome::Failed(err),
        }
    }

    /// One request to the sidecar and its 2xx reply's body.
    fn request(&self, method: &str, path: &str, body: &[u8]) -> Result<Vec<u8>, AgentError> {
        let failed = |_| AgentError::CallFailed;
        let mut tcp = TcpStream::connect_timeout(&self.sidecar, CALL_DEADLINE).map_err(failed)?;
        tcp.set_read_timeout(Some(CALL_DEADLINE)).map_err(failed)?;
        tcp.set_write_timeout(Some(CALL_DEADLINE)).map_err(failed)?;
        let mut out = request_head(
            method,
            path,
            "127.0.0.1",
            &[
                ("content-type", "application/json"),
                ("connection", "close"),
            ],
            body.len(),
        );
        out.extend_from_slice(body);
        tcp.write_all(&out).map_err(failed)?;
        // The driver keeps real time for the call's deadline, off the server's tick, on its
        // `Background` job: per-read timeouts alone would let a trickling sidecar run long.
        #[allow(clippy::disallowed_methods)]
        let started = std::time::Instant::now();
        // The reply may hold the session's key (ONLN-20): the reader wipes what it held on
        // drop, the reply is sized for the largest one so it never moves, each body taken is
        // wiped once copied, and the read buffer is wiped on the way out.
        let mut reader = ResponseReader::wiping(MAX_REPLY_BYTES);
        let mut buf = zeroize::Zeroizing::new([0u8; 4096]);
        let mut status = None;
        let mut reply = zeroize::Zeroizing::new(Vec::with_capacity(MAX_REPLY_BYTES));
        loop {
            while let Some(event) = reader.next_event().map_err(|_| AgentError::Malformed)? {
                match event {
                    Event::Head(head) => status = Some(head.status),
                    Event::Body(mut bytes) => {
                        reply.extend_from_slice(&bytes);
                        #[cfg(test)]
                        crate::join::wipe_hook::wiping("body", &bytes);
                        bytes.zeroize();
                    }
                    Event::End { .. } => {
                        // Handed out whole; the caller wipes it. Every other way out wipes it here.
                        return match status {
                            Some(200..=299) => Ok(std::mem::take(&mut *reply)),
                            _ => Err(AgentError::CallFailed),
                        };
                    }
                }
            }
            // A call to the local agent has a wall-clock deadline; it is not sim code.
            #[allow(clippy::disallowed_methods)]
            let late = started.elapsed() > CALL_DEADLINE;
            if late {
                return Err(AgentError::CallFailed);
            }
            match tcp.read(&mut buf[..]) {
                Ok(0) => reader.close(true),
                Ok(n) => reader.push(&buf[..n]),
                Err(_) => return Err(AgentError::CallFailed),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const SESSION: &str = "0123456789abcdef0011223344556677";

    /// ONLN-20: the sidecar path. A fake sidecar on loopback answers `GET /gameserver` with
    /// the session's key in its annotations, in small writes so the reader's buffer grows. The
    /// watch reads the key, and every buffer that held its hex was wiped before it was freed:
    /// the reader's (each time it grew and on drop), each body it handed out, the reply and the
    /// parsed JSON's strings. The reply is sized for the largest one, so it never moved.
    #[test]
    fn the_sidecar_path_wipes_every_buffer_that_held_the_key() {
        use std::net::TcpListener;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = format!(
            r#"{{"object_meta":{{"annotations":{{"{SESSION_ANNOTATION}":"{SESSION}","{JOIN_KEY_ID_ANNOTATION}":"1","{JOIN_KEY_ANNOTATION}":"{KEY}","padding":"{pad}"}}}},"status":{{"state":"Allocated"}}}}"#,
            pad = "p".repeat(6000)
        );
        let server = std::thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            let mut head = [0u8; 1024];
            let _ = tcp.read(&mut head).unwrap();
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            for part in reply.as_bytes().chunks(1000) {
                tcp.write_all(part).unwrap();
                tcp.flush().unwrap();
            }
        });
        let dir = std::env::temp_dir();
        let (_, driver) = fleet_agent(port, &dir.join("no-such-credential"), 60);
        crate::join::wipe_hook::watch(KEY.as_bytes());
        let reply = driver.request("GET", "/gameserver", b"").unwrap();
        assert_eq!(reply.capacity(), MAX_REPLY_BYTES, "the reply never moved");
        assert!(reply.windows(64).any(|w| w == KEY.as_bytes()));
        let mut held = crate::join::wipe_hook::held();
        // The bodies always held it; the reader's buffer did when it grew or was dropped with
        // the key still in what it holds.
        assert!(held.contains(&"body"), "{held:?}");
        assert!(
            held.iter()
                .all(|s| ["body", "reader", "reader_grown"].contains(s)),
            "{held:?}"
        );
        // The watch as the driver makes it: the reply and the parsed strings are wiped.
        let read = read_game_server(&reply);
        let mut reply = reply;
        crate::join::wipe_hook::wiping("reply", &reply);
        reply.zeroize();
        assert!(reply.iter().all(|b| *b == 0));
        held = crate::join::wipe_hook::held();
        assert_eq!(held, ["json", "reply"]);
        match read {
            Ok(GameServerState::Allocated(Some(key), _)) => assert_eq!(key.annotation_hex(), KEY),
            other => panic!("{other:?}"),
        }
        server.join().unwrap();
    }

    #[test]
    fn annotations_are_read_strictly() {
        let key = key_from_annotations(Some(SESSION), Some("1"), Some(KEY)).unwrap();
        assert_eq!(key.key_id(), 1);
        assert_eq!(
            key.session(),
            SessionId(0x0123_4567_89ab_cdef_0011_2233_4455_6677)
        );
        assert_eq!(key.annotation_hex(), KEY);
        let upper = KEY.to_uppercase();
        let short = &KEY[..62];
        let long = format!("{KEY}00");
        for (s, id, k) in [
            (None, Some("1"), Some(KEY)),
            (Some(SESSION), None, Some(KEY)),
            (Some(SESSION), Some("1"), None),
            (Some(&SESSION[..30]), Some("1"), Some(KEY)),
            (Some(SESSION), Some("01"), Some(KEY)),
            (Some(SESSION), Some("256"), Some(KEY)),
            (Some(SESSION), Some("+1"), Some(KEY)),
            (Some(SESSION), Some(" 1"), Some(KEY)),
            (Some(SESSION), Some("1"), Some(upper.as_str())),
            (Some(SESSION), Some("1"), Some(short)),
            (Some(SESSION), Some("1"), Some(long.as_str())),
            (Some(SESSION), Some("1"), Some(&KEY.replace('0', "g"))),
        ] {
            assert!(
                key_from_annotations(s, id, k).is_none(),
                "{s:?} {id:?} {k:?}"
            );
        }
    }

    #[test]
    fn the_game_server_reply_is_read() {
        let allocated = format!(
            r#"{{"object_meta":{{"annotations":{{"{SESSION_ANNOTATION}":"{SESSION}","{JOIN_KEY_ID_ANNOTATION}":"1","{JOIN_KEY_ANNOTATION}":"{KEY}"}}}},"status":{{"state":"Allocated"}}}}"#
        );
        match read_game_server(allocated.as_bytes()).unwrap() {
            GameServerState::Allocated(Some(k), _) => assert_eq!(k.annotation_hex(), KEY),
            other => panic!("{other:?}"),
        }
        let camel = allocated.replace("object_meta", "objectMeta");
        assert!(matches!(
            read_game_server(camel.as_bytes()).unwrap(),
            GameServerState::Allocated(Some(_), _)
        ));
        assert!(matches!(
            read_game_server(br#"{"status":{"state":"Allocated"}}"#).unwrap(),
            GameServerState::Allocated(None, _)
        ));
        for other in ["Ready", "Scheduled", "Shutdown", "Mystery"] {
            let body = format!(r#"{{"status":{{"state":"{other}"}}}}"#);
            assert!(matches!(
                read_game_server(body.as_bytes()).unwrap(),
                GameServerState::NotAllocated
            ));
        }
        assert!(matches!(read_game_server(b"{"), Err(AgentError::Malformed)));
        let placed = allocated.replace(
            r#""state":"Allocated""#,
            r#""state":"Allocated","address":"172.18.0.2","ports":[{"name":"game","port":7123}]"#,
        );
        match read_game_server(placed.as_bytes()).unwrap() {
            GameServerState::Allocated(Some(_), Some(at)) => {
                assert_eq!(at, SocketAddr::from(([172, 18, 0, 2], 7123)))
            }
            other => panic!("{other:?}"),
        }
        // Two ports, either order: the one named game (TRAN-43's gateway port beside it).
        for ports in [
            r#"[{"name":"game","port":7123},{"name":"gateway","port":7443}]"#,
            r#"[{"name":"gateway","port":7443},{"name":"game","port":7123}]"#,
        ] {
            let placed = allocated.replace(
                r#""state":"Allocated""#,
                &format!(r#""state":"Allocated","address":"172.18.0.2","ports":{ports}"#),
            );
            match read_game_server(placed.as_bytes()).unwrap() {
                GameServerState::Allocated(Some(_), Some(at)) => {
                    assert_eq!(at, SocketAddr::from(([172, 18, 0, 2], 7123)), "{ports}")
                }
                other => panic!("{other:?}"),
            }
        }
        for status in [
            // Two ports and none named game: never the first.
            r#""address":"172.18.0.2","ports":[{"name":"gateway","port":7443},{"name":"x","port":7123}]"#,
            // A lone gateway port is not the game's.
            r#""address":"172.18.0.2","ports":[{"name":"gateway","port":7443}]"#,
            r#""address":"node-1","ports":[{"port":7123}]"#,
            r#""address":"172.18.0.2","ports":[]"#,
            r#""address":"172.18.0.2","ports":[{"port":70000}]"#,
            r#""address":"172.18.0.2""#,
        ] {
            let body = format!(r#"{{"status":{{"state":"Allocated",{status}}}}}"#);
            assert!(matches!(
                read_game_server(body.as_bytes()).unwrap(),
                GameServerState::Allocated(None, None)
            ));
        }
    }

    #[test]
    fn no_reply_bytes_make_the_reader_panic() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let seed = br#"{"object_meta":{"annotations":{"a":"b"}},"status":{"state":"Allocated"}}"#;
        for _ in 0..5_000 {
            let mut bytes = seed.to_vec();
            for _ in 0..4 {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let i = (x as usize) % bytes.len();
                bytes[i] = (x >> 32) as u8;
            }
            let _ = read_game_server(&bytes);
        }
    }

    #[test]
    fn the_port_comes_only_from_the_variable() {
        assert_eq!(sdk_port(None), Ok(DEFAULT_SDK_PORT));
        assert_eq!(sdk_port(Some("9400")), Ok(9400));
        for bad in ["", "0", "70000", "127.0.0.1:9358", "-1", "x"] {
            assert_eq!(sdk_port(Some(bad)), Err(AgentError::BadPort), "{bad}");
        }
    }
}
