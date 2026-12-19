//! The gRPC-Web transport (ONLN-11): the real [`OnlineTransport`], as three handles over one call
//! table (reviews/onln11-expansion-review.md, "The shape").
//!
//! | Handle | Runs on | May block |
//! |---|---|---|
//! | [`GrpcWebTransport`] (the front) | the owner's thread, inside [`crate::OnlineClient`] | never |
//! | [`GrpcWebDriver`] | a `Background` kernel job, one at a time | never: its sockets are non-blocking |
//! | [`GrpcWebConnector`] | a `Background` kernel job, one at a time | name lookup, TCP connect and the TLS handshake only |
//!
//! **Driving it.** The owner keeps the front in its `OnlineClient` and moves the driver and the
//! connector into its IO jobs. Each frame it spawns a driver job while
//! [`GrpcWebTransport::wants_drive`] holds and none is running, and a connector job while
//! [`GrpcWebTransport::wants_connect`] holds and none is running. So at most one kernel worker
//! is ever held by blocking online IO, and the owner never waits on either. `wants_drive()`
//! stays true while an idle connection is open, up to `IDLE_CLOSE` after the last call, so a
//! cheap driver job runs each frame in that time; that is expected, not a leak:
//!
//! ```text
//! if client.transport().wants_drive() && driver_job.is_none() {
//!     let mut driver = driver_slot.take();          // back in the slot when the job ends
//!     driver_job = Some(jobs.spawn(BACKGROUND, move || { driver.drive(now()); /* return it */ }));
//! }
//! // the same for the connector, with `wants_connect` and `connect(now)`
//! ```
//!
//! The table's lock is held only for bookkeeping, never across a socket call, a name lookup, a
//! TLS step or an allocation that grows with a reply. `euc_online` spawns no thread.
//!
//! **Time.** A call is on time when `drive` completes its reply at a `now` on or before its
//! deadline; a reply that sat in the socket while the driver job was late counts as late. The
//! connector reads the clock afresh before each blocking step and bounds the step by what is
//! left of the latest deadline among the calls waiting when the open began, since an open
//! serves the pool; an earlier call still reports `Timeout` at its own deadline; std cannot bound a name lookup, so a lookup may hold the
//! connector's worker for the system resolver's own timeout. The front still reports `Timeout`
//! at the deadline. The handshake uses per-syscall timeouts inside `euc_tls`, so a peer that
//! trickles handshake bytes can hold the connector past the deadline; that costs one
//! `Background` worker and no new connections, never the owner (ruling, Q4).
//!
//! **Trust store.** The platform trust store is read by the connector on its first TLS open,
//! never in [`grpc_web()`](fn@crate::grpc_web) (ruling, N6).

// The front is all a web build has; the bookkeeping only the socket side uses is unused there.
#![cfg_attr(target_family = "wasm", allow(dead_code, unused_imports))]

use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use web_time::Instant;

use crate::grpc_web::{self, MAX_AUTH_BYTES, MAX_MESSAGE_BYTES};
use crate::wiped::Wiped;
use crate::{CallId, CallPoll, Method, OnlineError, OnlineTransport, REPLY_LINGER};

/// The most open connections, one call each.
pub const MAX_CONNECTIONS: usize = 4;
/// The most calls queued or in flight; `start` refuses more.
pub const MAX_QUEUED_CALLS: usize = 64;
/// An idle keep-alive connection is closed after this, below the usual 60 s or more of ingress
/// and server idle timeouts.
pub const IDLE_CLOSE: Duration = Duration::from_secs(30);
/// The age of a name lookup after which the next open looks the name up again.
pub const DNS_REFRESH: Duration = Duration::from_secs(5 * 60);
/// The back-off after a failed name lookup, during which no new lookup runs.
pub const LOOKUP_RETRY: Duration = Duration::from_secs(5);
/// The most addresses tried per open.
pub const MAX_ADDRESSES: usize = 4;
/// The driver's read buffer: replies are fed in bounded reads.
const READ_CHUNK: usize = 16 * 1024;

fn transport(what: &str) -> OnlineError {
    OnlineError::Transport(what.to_string())
}

// ---- The call table ----------------------------------------------------------------------

#[derive(Debug)]
enum CallState {
    /// Waiting for a connection: the request is still here.
    Queued {
        /// The caller's account token, copied for this call and wiped when dropped (ONLN-28).
        auth: Option<zeroize::Zeroizing<Vec<u8>>>,
        /// The encoded request; a Login's holds the platform token. Wiped once encoded, or
        /// when the call is cancelled, failed or forgotten while queued (ONLN-30).
        request: Wiped,
    },
    /// On a connection the driver holds.
    InFlight,
    /// The reply, kept until polled or [`REPLY_LINGER`] past the deadline. A login reply holds
    /// the account token, so a reply the client never takes (cancelled, expired, or the
    /// transport dropped) is wiped (ONLN-32); a polled one is the client's to wipe (ONLN-30).
    Done(Result<Wiped, OnlineError>),
}

#[derive(Debug)]
struct CallEntry {
    method: Method,
    deadline: Instant,
    state: CallState,
}

/// The state the three handles share. Kept small: no socket, no reply bytes in flight.
#[derive(Default)]
struct Table {
    next_id: u64,
    calls: BTreeMap<CallId, CallEntry>,
    /// Connections the connector opened, waiting for the driver.
    handoff: Vec<Box<dyn Conn>>,
    /// Connections the driver holds.
    open: usize,
    /// Opens the connector should make; set by the driver.
    want_connections: usize,
    /// Opens in progress.
    connecting: usize,
    front_dropped: bool,
}

impl Table {
    fn queued(&self) -> impl Iterator<Item = (&CallId, &CallEntry)> {
        self.calls
            .iter()
            .filter(|(_, c)| matches!(c.state, CallState::Queued { .. }))
    }

    /// Fails the given calls that are still waiting for a connection, at once. A call queued
    /// later stays queued for the next open.
    fn fail_queued(&mut self, ids: &[CallId], err: &OnlineError) {
        for id in ids {
            if let Some(call) = self.calls.get_mut(id)
                && matches!(call.state, CallState::Queued { .. })
            {
                call.state = CallState::Done(Err(err.clone()));
            }
        }
    }
}

fn lock(table: &Mutex<Table>) -> MutexGuard<'_, Table> {
    table
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

// ---- The front ---------------------------------------------------------------------------

/// The front: the [`OnlineTransport`] an [`crate::OnlineClient`] owns. Nothing here blocks or
/// touches a socket, so it builds for every target.
pub struct GrpcWebTransport {
    table: Arc<Mutex<Table>>,
}

impl std::fmt::Debug for GrpcWebTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let table = lock(&self.table);
        f.debug_struct("GrpcWebTransport")
            .field("calls", &table.calls.len())
            .field("open", &table.open)
            .finish()
    }
}

impl GrpcWebTransport {
    /// Whether the driver has work: calls, open connections, or connections to take over.
    pub fn wants_drive(&self) -> bool {
        let table = lock(&self.table);
        !table.calls.is_empty() || table.open > 0 || !table.handoff.is_empty()
    }

    /// Whether the call's reply is in, so a [`OnlineTransport::poll`] would be ready. Does not
    /// take it.
    pub fn is_ready(&self, call: CallId) -> bool {
        lock(&self.table)
            .calls
            .get(&call)
            .is_some_and(|c| matches!(c.state, CallState::Done(_)))
    }

    /// Whether the connector has an open to make.
    pub fn wants_connect(&self) -> bool {
        lock(&self.table).want_connections > 0
    }
}

impl Drop for GrpcWebTransport {
    fn drop(&mut self) {
        lock(&self.table).front_dropped = true;
    }
}

impl OnlineTransport for GrpcWebTransport {
    fn start(
        &mut self,
        method: Method,
        auth: Option<&[u8]>,
        request: Vec<u8>,
        deadline: Instant,
    ) -> Result<CallId, OnlineError> {
        if request.len() > MAX_MESSAGE_BYTES {
            return Err(transport("request too large"));
        }
        if auth.is_some_and(|token| token.len() > MAX_AUTH_BYTES) {
            return Err(transport("auth token too large"));
        }
        let mut table = lock(&self.table);
        let active = table
            .calls
            .values()
            .filter(|c| !matches!(c.state, CallState::Done(_)))
            .count();
        if active >= MAX_QUEUED_CALLS {
            return Err(transport("too many calls"));
        }
        table.next_id += 1;
        let id = CallId(table.next_id);
        table.calls.insert(
            id,
            CallEntry {
                method,
                deadline,
                state: CallState::Queued {
                    auth: auth.map(|token| zeroize::Zeroizing::new(token.to_vec())),
                    request: Wiped::new("queued request", request),
                },
            },
        );
        Ok(id)
    }

    fn poll(&mut self, call: CallId) -> CallPoll {
        let mut table = lock(&self.table);
        match table.calls.get(&call).map(|c| &c.state) {
            None => CallPoll::Ready(Err(OnlineError::Cancelled)),
            Some(CallState::Done(_)) => match table.calls.remove(&call).map(|c| c.state) {
                Some(CallState::Done(result)) => CallPoll::Ready(result.map(Wiped::into_bytes)),
                _ => CallPoll::Ready(Err(OnlineError::Cancelled)),
            },
            Some(_) => CallPoll::Pending,
        }
    }

    fn cancel(&mut self, call: CallId) {
        // A queued call is never sent; an in-flight call's connection is closed at the next
        // drive, which no longer finds it here.
        lock(&self.table).calls.remove(&call);
    }
}

// ---- Connections -------------------------------------------------------------------------

/// A connection the driver reads and writes without blocking: a `TcpStream`, a `TlsStream`
/// or, in tests, a scripted stream.
pub(crate) trait Conn: Read + Write + Send {
    /// Best-effort orderly close, without blocking (TLS close_notify).
    fn close(&mut self) {}
}

// ---- The socket side: not built for WebAssembly -------------------------------------------

#[cfg(not(target_family = "wasm"))]
pub use native::{
    grpc_web, grpc_web_with_resolver, GrpcWebConnector, GrpcWebDriver, GrpcWebEndpoint, Resolver,
    Security,
};

#[cfg(not(target_family = "wasm"))]
mod native {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};

    /// How the transport reaches the service.
    #[derive(Clone, PartialEq, Eq)]
    pub enum Security {
        /// TLS through `euc_tls`, checked against these roots.
        Tls(euc_tls::TlsRoots),
        /// Plain HTTP, only to a loopback IP literal or `localhost` (tests and local services).
        PlainLoopback,
    }

    impl std::fmt::Debug for Security {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Security::Tls(roots) => write!(f, "Tls({roots:?})"),
                Security::PlainLoopback => f.write_str("PlainLoopback"),
            }
        }
    }

    /// Where the services are.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct GrpcWebEndpoint {
        /// A DNS name or an IP literal, with no port or brackets.
        pub host: String,
        pub port: u16,
        pub security: Security,
    }

    impl GrpcWebEndpoint {
        /// TLS to `host:port`, checked against `roots`.
        pub fn tls(host: impl Into<String>, port: u16, roots: euc_tls::TlsRoots) -> Self {
            Self {
                host: host.into(),
                port,
                security: Security::Tls(roots),
            }
        }

        /// Plain HTTP to a loopback literal or `localhost`.
        pub fn plain_loopback(host: impl Into<String>, port: u16) -> Self {
            Self {
                host: host.into(),
                port,
                security: Security::PlainLoopback,
            }
        }
    }

    /// The loopback addresses a plain endpoint may use, with no name lookup: a loopback IP literal
    /// (IPv4-mapped included), or `localhost`, which is `127.0.0.1` then `::1` (RFC 6761 §6.3).
    fn loopback_addresses(host: &str) -> Option<Vec<IpAddr>> {
        if host.eq_ignore_ascii_case("localhost") {
            return Some(vec![
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                IpAddr::V6(Ipv6Addr::LOCALHOST),
            ]);
        }
        let ip: IpAddr = host.parse().ok()?;
        let loopback = match ip {
            IpAddr::V4(v4) => v4.is_loopback(),
            IpAddr::V6(v6) => {
                v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
            }
        };
        loopback.then(|| vec![ip])
    }

    /// Builds the three handles over one call table. Never resolves a name: a bad host, or a plain
    /// endpoint that is not a loopback literal or `localhost`, fails here.
    pub fn grpc_web(
        endpoint: GrpcWebEndpoint,
    ) -> Result<(GrpcWebTransport, GrpcWebDriver, GrpcWebConnector), OnlineError> {
        grpc_web_with_resolver(endpoint, Box::new(system_resolver))
    }

    /// [`grpc_web`] with the connector's name lookup replaced, for tests of the cache rules.
    #[doc(hidden)]
    pub fn grpc_web_with_resolver(
        endpoint: GrpcWebEndpoint,
        resolver: Resolver,
    ) -> Result<(GrpcWebTransport, GrpcWebDriver, GrpcWebConnector), OnlineError> {
        if !grpc_web::host_is_valid(&endpoint.host) {
            return Err(transport("bad endpoint host"));
        }
        let fixed = match &endpoint.security {
            Security::PlainLoopback => {
                let Some(ips) = loopback_addresses(&endpoint.host) else {
                    return Err(transport(
                        "plain HTTP goes only to a loopback address or localhost",
                    ));
                };
                Some(ips)
            }
            Security::Tls(_) => endpoint.host.parse::<IpAddr>().ok().map(|ip| vec![ip]),
        };
        // The TLS client is built by the connector on its first TLS open: building it may read
        // the platform trust store, which is blocking IO (ruling, N6).
        let roots = match endpoint.security {
            Security::Tls(roots) => Some(roots),
            Security::PlainLoopback => None,
        };
        let table = Arc::new(Mutex::new(Table::default()));
        let front = GrpcWebTransport {
            table: Arc::clone(&table),
        };
        let driver = GrpcWebDriver {
            table: Arc::clone(&table),
            host_header: grpc_web::host_header(&endpoint.host, endpoint.port),
            conns: Vec::new(),
        };
        let connector = GrpcWebConnector {
            table,
            host: endpoint.host,
            port: endpoint.port,
            roots,
            tls: None,
            cache: DnsCache::new(fixed.map(|ips| {
                ips.into_iter()
                    .map(|ip| SocketAddr::new(ip, endpoint.port))
                    .collect()
            })),
            resolver,
        };
        Ok((front, driver, connector))
    }

    /// A name lookup: the addresses for `host:port`, in the resolver's order.
    pub type Resolver = Box<dyn FnMut(&str, u16) -> std::io::Result<Vec<SocketAddr>> + Send>;

    fn system_resolver(host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
        use std::net::ToSocketAddrs;
        Ok((host, port).to_socket_addrs()?.collect())
    }

    impl Conn for TcpStream {
        fn close(&mut self) {
            let _ = self.shutdown(std::net::Shutdown::Both);
        }
    }

    impl Conn for euc_tls::TlsStream {
        fn close(&mut self) {
            let _ = euc_tls::TlsStream::close(self);
        }
    }

    enum Phase {
        /// Waiting for a call. `checked`: fresh from the connector, so no liveness check is needed.
        Idle { since: Instant, checked: bool },
        /// Sending a request: `bytes[at..]` not yet taken.
        Writing {
            call: CallId,
            bytes: grpc_web::RequestBytes,
            at: usize,
        },
        /// Reading the reply.
        Reading {
            call: CallId,
            reader: Box<grpc_web::ResponseReader>,
        },
    }

    /// A queued call given to a connection: its id, method, deadline, auth token and request.
    type Assigned = (
        CallId,
        Method,
        Instant,
        Option<zeroize::Zeroizing<Vec<u8>>>,
        Wiped,
    );

    struct Connection {
        stream: Box<dyn Conn>,
        phase: Phase,
    }

    impl Connection {
        fn call(&self) -> Option<CallId> {
            match &self.phase {
                Phase::Writing { call, .. } | Phase::Reading { call, .. } => Some(*call),
                Phase::Idle { .. } => None,
            }
        }
    }

    /// What one step of a connection came to.
    enum Step {
        /// Keep the connection.
        Keep,
        /// A finished call: its result, and whether the connection can carry another.
        Finished {
            call: CallId,
            /// Wiped if it never reaches the table, as a call cancelled or timed out meanwhile.
            result: Result<Wiped, OnlineError>,
            reusable: bool,
        },
    }

    /// One non-blocking liveness check of an idle connection: only `WouldBlock` means alive.
    fn alive(stream: &mut dyn Conn) -> bool {
        let mut byte = [0u8; 1];
        loop {
            match stream.read(&mut byte) {
                Err(err) if err.kind() == ErrorKind::WouldBlock => return true,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                _ => return false,
            }
        }
    }

    /// Writes what it can of a request, then flushes. `Ok(true)` once all of it reached the socket.
    /// Bytes a write has taken are never offered again.
    fn write_some(stream: &mut dyn Conn, bytes: &[u8], at: &mut usize) -> std::io::Result<bool> {
        while *at < bytes.len() {
            match stream.write(&bytes[*at..]) {
                Ok(0) => return Ok(false),
                Ok(n) => *at += n,
                Err(err) if err.kind() == ErrorKind::WouldBlock => return Ok(false),
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
        loop {
            match stream.flush() {
                Ok(()) => return Ok(true),
                Err(err) if err.kind() == ErrorKind::WouldBlock => return Ok(false),
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
    }

    /// Reads what has arrived of a reply.
    fn read_some(
        stream: &mut dyn Conn,
        call: CallId,
        reader: &mut grpc_web::ResponseReader,
    ) -> Step {
        // Wiped when the read ends: a login reply's token passes through it (ONLN-32).
        let mut buf = zeroize::Zeroizing::new([0u8; READ_CHUNK]);
        let finished = |reply: grpc_web::Reply| Step::Finished {
            call,
            result: reply.result.map(|bytes| Wiped::new("reply", bytes)),
            reusable: reply.reusable,
        };
        let failed = |err: OnlineError| Step::Finished {
            call,
            result: Err(err),
            reusable: false,
        };
        loop {
            let read = match stream.read(&mut buf[..]) {
                Ok(n) => n,
                Err(err) if err.kind() == ErrorKind::WouldBlock => return Step::Keep,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                // TCP closed without close_notify: only a body already complete may stand.
                Err(err) if err.kind() == ErrorKind::UnexpectedEof => {
                    return match reader.finish(false) {
                        Ok(reply) => finished(reply),
                        Err(err) => failed(err),
                    };
                }
                Err(_) => return failed(transport("read failed")),
            };
            if read == 0 {
                return match reader.finish(true) {
                    Ok(reply) => finished(reply),
                    Err(err) => failed(err),
                };
            }
            match reader.feed(&buf[..read]) {
                Ok(Some(reply)) => return finished(reply),
                Ok(None) => {}
                Err(err) => return failed(err),
            }
        }
    }

    // ---- The driver --------------------------------------------------------------------------

    /// The driver: all socket IO after the handshake, none of it blocking. Run [`Self::drive`] on a
    /// `Background` job, one at a time.
    pub struct GrpcWebDriver {
        table: Arc<Mutex<Table>>,
        host_header: String,
        conns: Vec<Connection>,
    }

    impl std::fmt::Debug for GrpcWebDriver {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("GrpcWebDriver")
                .field("connections", &self.conns.len())
                .finish()
        }
    }

    impl GrpcWebDriver {
        /// Takes over a connection directly, for tests of the state machine over a scripted stream.
        #[cfg(test)]
        fn adopt(&mut self, stream: Box<dyn Conn>, now: Instant) {
            self.conns.push(Connection {
                stream,
                phase: Phase::Idle {
                    since: now,
                    checked: true,
                },
            });
            lock(&self.table).open = self.conns.len();
        }

        /// Does what IO it can without blocking, as of `now`: forgets expired calls and replies,
        /// closes the connections of cancelled or expired calls and idle ones, checks idle
        /// connections before reuse, writes requests and reads replies. Returns whether there is
        /// still work (calls or connections).
        pub fn drive(&mut self, now: Instant) -> bool {
            // 1. Bookkeeping under the lock: new connections, expiry, which calls are live.
            let (live, queued, dropped) = {
                let mut table = lock(&self.table);
                for stream in table.handoff.drain(..) {
                    self.conns.push(Connection {
                        stream,
                        phase: Phase::Idle {
                            since: now,
                            checked: true,
                        },
                    });
                }
                if !table.front_dropped {
                    table.calls.retain(|_, call| match call.state {
                        CallState::Done(_) => now <= call.deadline + REPLY_LINGER,
                        _ => now <= call.deadline,
                    });
                }
                let live: Vec<CallId> = table
                    .calls
                    .iter()
                    .filter(|(_, c)| matches!(c.state, CallState::InFlight))
                    .map(|(id, _)| *id)
                    .collect();
                (live, table.queued().count(), table.front_dropped)
            };
            if dropped {
                for conn in &mut self.conns {
                    conn.stream.close();
                }
                self.conns.clear();
                let mut table = lock(&self.table);
                table.open = 0;
                table.calls.clear();
                table.want_connections = 0;
                return false;
            }

            // 2. Close connections whose call was cancelled or expired, and idle ones past
            //    IDLE_CLOSE. Then, before an idle connection takes a call, one non-blocking
            //    read checks it is still open; a fresh one from the connector needs no check.
            //    No lock is held for IO.
            let mut wanted = queued;
            self.conns.retain_mut(|conn| {
                let keep = match (&conn.phase, conn.call()) {
                    (_, Some(call)) => live.contains(&call),
                    (Phase::Idle { since, checked }, None) => {
                        if now.saturating_duration_since(*since) >= IDLE_CLOSE {
                            false
                        } else if wanted == 0 {
                            true
                        } else if *checked || alive(conn.stream.as_mut()) {
                            wanted -= 1;
                            true
                        } else {
                            false
                        }
                    }
                    _ => true,
                };
                if !keep {
                    conn.stream.close();
                }
                keep
            });

            // 3. Give queued calls to idle connections, oldest call first. Only connections
            //    checked above (or fresh) take one.
            let idle: Vec<usize> = (0..self.conns.len())
                .filter(|&i| matches!(self.conns[i].phase, Phase::Idle { .. }))
                .take(queued)
                .collect();
            let assigned: Vec<Assigned> = {
                let mut table = lock(&self.table);
                let ids: Vec<CallId> = table.queued().map(|(id, _)| *id).take(idle.len()).collect();
                ids.into_iter()
                    .filter_map(|id| {
                        let call = table.calls.get_mut(&id)?;
                        let CallState::Queued { auth, request } =
                            std::mem::replace(&mut call.state, CallState::InFlight)
                        else {
                            return None;
                        };
                        Some((id, call.method, call.deadline, auth, request))
                    })
                    .collect()
            };
            for ((call, method, deadline, auth, request), &i) in assigned.into_iter().zip(&idle) {
                // grpc-timeout counts the time the call spent queued.
                let left = deadline.saturating_duration_since(now);
                let bytes = grpc_web::encode_request(
                    method.path(),
                    &self.host_header,
                    auth.as_ref().map(|token| token.as_slice()),
                    left,
                    &request,
                );
                // The token's copy and the encoded request are wiped here (ONLN-30); the request
                // bytes, when the write is done and the phase moves on, or when the connection
                // drops (ONLN-28).
                drop(auth);
                drop(request);
                self.conns[i].phase = Phase::Writing { call, bytes, at: 0 };
            }

            // 4. Write and read, without blocking.
            let mut results = Vec::new();
            let mut i = 0;
            while i < self.conns.len() {
                let step = step(&mut self.conns[i]);
                match step {
                    Step::Keep => i += 1,
                    Step::Finished {
                        call,
                        result,
                        reusable,
                    } => {
                        results.push((call, result));
                        if reusable {
                            self.conns[i].phase = Phase::Idle {
                                since: now,
                                checked: false,
                            };
                            i += 1;
                        } else {
                            self.conns.swap_remove(i).stream.close();
                        }
                    }
                }
            }

            // 5. Results back to the table, and how many opens the connector should make.
            let mut table = lock(&self.table);
            for (call, result) in results {
                // A call cancelled meanwhile is gone: its reply is dropped, and wiped.
                if let Some(entry) = table.calls.get_mut(&call)
                    && matches!(entry.state, CallState::InFlight)
                {
                    entry.state = CallState::Done(result);
                }
            }
            // A finished connection that was not reused, or a call that ended meanwhile: an idle
            // connection that is still idle can take a queued call next drive.
            let idle_now = self
                .conns
                .iter()
                .filter(|c| matches!(c.phase, Phase::Idle { .. }))
                .count();
            let queued = table.queued().count();
            let room = MAX_CONNECTIONS
                .saturating_sub(self.conns.len() + table.connecting + table.handoff.len());
            table.want_connections = queued
                .saturating_sub(idle_now + table.connecting + table.handoff.len())
                .min(room);
            table.open = self.conns.len();
            !table.calls.is_empty() || !self.conns.is_empty()
        }
    }

    /// One connection's write or read, as far as it goes without blocking.
    fn step(conn: &mut Connection) -> Step {
        let stream = conn.stream.as_mut();
        match &mut conn.phase {
            Phase::Idle { .. } => Step::Keep,
            Phase::Writing { call, bytes, at } => {
                let call = *call;
                match write_some(stream, bytes, at) {
                    Ok(true) => {
                        let mut reader = Box::new(grpc_web::ResponseReader::new());
                        let step = read_some(stream, call, &mut reader);
                        if matches!(step, Step::Keep) {
                            conn.phase = Phase::Reading { call, reader };
                        }
                        step
                    }
                    Ok(false) => Step::Keep,
                    Err(_) => Step::Finished {
                        call,
                        result: Err(transport("write failed")),
                        reusable: false,
                    },
                }
            }
            Phase::Reading { call, reader } => {
                let call = *call;
                read_some(stream, call, reader)
            }
        }
    }

    // ---- The connector -----------------------------------------------------------------------

    /// The cache of the service's addresses (ruling, Q2).
    #[derive(Debug)]
    struct DnsCache {
        /// Addresses that need no lookup: an IP literal, or loopback for a plain endpoint.
        fixed: Option<Vec<SocketAddr>>,
        addrs: Vec<SocketAddr>,
        looked_up: Option<Instant>,
        retry_after: Option<Instant>,
        /// Every cached address failed at the last open.
        all_failed: bool,
        last_good: Option<SocketAddr>,
    }

    impl DnsCache {
        fn new(fixed: Option<Vec<SocketAddr>>) -> Self {
            Self {
                fixed,
                addrs: Vec::new(),
                looked_up: None,
                retry_after: None,
                all_failed: false,
                last_good: None,
            }
        }

        /// The addresses to try for an open, at most [`MAX_ADDRESSES`], the last good one first.
        fn addresses(
            &mut self,
            now: Instant,
            mut lookup: impl FnMut() -> std::io::Result<Vec<SocketAddr>>,
        ) -> Result<Vec<SocketAddr>, OnlineError> {
            let mut addrs = match &self.fixed {
                Some(fixed) => fixed.clone(),
                None => {
                    let stale = self
                        .looked_up
                        .is_none_or(|at| now.saturating_duration_since(at) >= DNS_REFRESH);
                    let backing_off = self.retry_after.is_some_and(|until| now < until);
                    if (stale || self.all_failed) && !backing_off {
                        match lookup() {
                            Ok(found) if !found.is_empty() => {
                                self.addrs = found;
                                self.looked_up = Some(now);
                                self.retry_after = None;
                                self.all_failed = false;
                            }
                            // Stale-on-error: keep the old addresses, and back off.
                            _ => self.retry_after = Some(now + LOOKUP_RETRY),
                        }
                    }
                    self.addrs.clone()
                }
            };
            if addrs.is_empty() {
                return Err(transport("name lookup failed"));
            }
            if let Some(good) = self.last_good
                && let Some(at) = addrs.iter().position(|a| *a == good)
            {
                let good = addrs.remove(at);
                addrs.insert(0, good);
            }
            addrs.truncate(MAX_ADDRESSES);
            Ok(addrs)
        }

        fn opened(&mut self, addr: SocketAddr) {
            self.last_good = Some(addr);
            self.all_failed = false;
        }

        fn all_failed(&mut self) {
            self.all_failed = true;
        }
    }

    /// Each try's share of what is left of the deadline: the remaining time divided by the
    /// addresses left to try. `None` when no time is left, so the open fails without connecting.
    fn try_budget(remaining: Duration, addresses_left: usize) -> Option<Duration> {
        let share = remaining / u32::try_from(addresses_left.max(1)).unwrap_or(u32::MAX);
        (!share.is_zero()).then_some(share)
    }

    /// The clock, read afresh before each blocking step (ruling, Q4).
    fn step_clock() -> Instant {
        // The connector bounds blocking steps by real time, off the fixed tick.
        #[allow(clippy::disallowed_methods)]
        Instant::now()
    }

    /// The connector: the only blocking steps (name lookup, TCP connect, TLS handshake), one open
    /// per call. Run [`Self::connect`] on a `Background` job, one at a time. A name lookup may hold
    /// its worker for the system resolver's own timeout; that is why only one runs at a time. The
    /// platform trust store is read by the connector on its first TLS open, never in
    /// [`grpc_web()`](fn@crate::grpc_web).
    pub struct GrpcWebConnector {
        table: Arc<Mutex<Table>>,
        host: String,
        port: u16,
        /// The roots for a TLS endpoint; `None` for plain HTTP.
        roots: Option<euc_tls::TlsRoots>,
        /// Built from `roots` on the first TLS open; a failure is not kept.
        tls: Option<euc_tls::TlsClient>,
        cache: DnsCache,
        resolver: Resolver,
    }

    impl std::fmt::Debug for GrpcWebConnector {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("GrpcWebConnector")
                .field("host", &self.host)
                .field("port", &self.port)
                .field("tls", &self.roots.is_some())
                .finish_non_exhaustive()
        }
    }

    impl GrpcWebConnector {
        /// Makes one open if the driver asked for one, as of `now`. Returns whether it did work.
        /// The open serves the pool, so it is bounded by the latest deadline of the calls still
        /// live and waiting when it begins. On failure those calls, if still waiting, fail at once
        /// with the step's error; a call queued during the open waits for the next one.
        pub fn connect(&mut self, now: Instant) -> bool {
            let (waiting, deadline) = {
                let mut table = lock(&self.table);
                if table.front_dropped || table.want_connections == 0 {
                    return false;
                }
                let waiting: Vec<(CallId, Instant)> = table
                    .queued()
                    .filter(|(_, c)| c.deadline > now)
                    .map(|(id, c)| (*id, c.deadline))
                    .collect();
                let Some(deadline) = waiting.iter().map(|(_, d)| *d).max() else {
                    table.want_connections = 0;
                    return false;
                };
                table.want_connections -= 1;
                table.connecting += 1;
                (waiting, deadline)
            };
            let opened = self.open(now, deadline);
            let mut table = lock(&self.table);
            table.connecting -= 1;
            match opened {
                // Into the pool even if its call was cancelled meanwhile.
                Ok(stream) => table.handoff.push(stream),
                Err(err) => {
                    let ids: Vec<CallId> = waiting.into_iter().map(|(id, _)| id).collect();
                    table.fail_queued(&ids, &err);
                }
            }
            true
        }

        fn open(&mut self, now: Instant, deadline: Instant) -> Result<Box<dyn Conn>, OnlineError> {
            if let (Some(roots), None) = (&self.roots, &self.tls) {
                let client = euc_tls::TlsClient::new(roots)
                    .map_err(|err| OnlineError::Transport(format!("tls: {err}")))?;
                self.tls = Some(client);
            }
            let (host, port) = (self.host.clone(), self.port);
            let resolver = &mut self.resolver;
            let addrs = self.cache.addresses(now, || resolver(&host, port))?;
            for (i, addr) in addrs.iter().enumerate() {
                let remaining = deadline.saturating_duration_since(step_clock());
                let Some(budget) = try_budget(remaining, addrs.len() - i) else {
                    return Err(transport("the deadline passed before a connection"));
                };
                if let Ok(tcp) = TcpStream::connect_timeout(addr, budget) {
                    // A TLS failure is about the service, not the address: no other address
                    // is tried.
                    let stream = self.finish(tcp, deadline)?;
                    self.cache.opened(*addr);
                    return Ok(stream);
                }
            }
            self.cache.all_failed();
            Err(transport("connect failed"))
        }

        /// The handshake, if any, then the socket goes non-blocking for the driver.
        fn finish(&self, tcp: TcpStream, deadline: Instant) -> Result<Box<dyn Conn>, OnlineError> {
            let io = |_| transport("connect failed");
            let _ = tcp.set_nodelay(true);
            let Some(tls) = &self.tls else {
                tcp.set_nonblocking(true).map_err(io)?;
                return Ok(Box::new(tcp));
            };
            let remaining = deadline.saturating_duration_since(step_clock());
            if remaining.is_zero() {
                return Err(transport("the deadline passed before a connection"));
            }
            tcp.set_read_timeout(Some(remaining)).map_err(io)?;
            tcp.set_write_timeout(Some(remaining)).map_err(io)?;
            let stream = tls
                .connect(&self.host, tcp)
                .map_err(|err| OnlineError::Transport(format!("tls: {err}")))?;
            let sock = stream.tcp();
            sock.set_read_timeout(None).map_err(io)?;
            sock.set_write_timeout(None).map_err(io)?;
            sock.set_nonblocking(true).map_err(io)?;
            Ok(Box::new(stream))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn addr(last: u8) -> SocketAddr {
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, last)), 443)
        }

        #[test]
        fn plain_accepts_only_loopback_literals_and_localhost() {
            for good in [
                "127.0.0.1",
                "127.9.9.9",
                "::1",
                "::ffff:127.0.0.1",
                "localhost",
                "LocalHost",
            ] {
                assert!(
                    grpc_web(GrpcWebEndpoint::plain_loopback(good, 8080)).is_ok(),
                    "{good}"
                );
            }
            for bad in [
                "10.0.0.1",
                "example.com",
                "localhost.example",
                "0.0.0.0",
                "::",
            ] {
                assert!(
                    grpc_web(GrpcWebEndpoint::plain_loopback(bad, 8080)).is_err(),
                    "{bad}"
                );
            }
            assert_eq!(
                loopback_addresses("localhost"),
                Some(vec![
                    IpAddr::V4(Ipv4Addr::LOCALHOST),
                    IpAddr::V6(Ipv6Addr::LOCALHOST)
                ])
            );
        }

        #[test]
        fn bad_host_refused_at_new() {
            for bad in ["a b", "svc:443", "[::1]", "x\r\ny", ""] {
                let endpoint = GrpcWebEndpoint::tls(bad, 443, euc_tls::TlsRoots::Platform);
                assert_eq!(
                    grpc_web(endpoint).err(),
                    Some(transport("bad endpoint host")),
                    "{bad:?}"
                );
            }
        }

        #[test]
        fn dns_cache_rules() {
            let t0 = step_clock();
            let mut cache = DnsCache::new(None);
            let mut lookups = 0;
            // The first open looks up; the next within DNS_REFRESH does not.
            let got = cache.addresses(t0, || {
                lookups += 1;
                Ok(vec![addr(1), addr(2)])
            });
            assert_eq!(got, Ok(vec![addr(1), addr(2)]));
            let got = cache.addresses(t0 + Duration::from_secs(60), || {
                lookups += 1;
                Ok(vec![addr(9)])
            });
            assert_eq!((got, lookups), (Ok(vec![addr(1), addr(2)]), 1));
            // The last good address goes first.
            cache.opened(addr(2));
            assert_eq!(
                cache.addresses(t0, || unreachable!()),
                Ok(vec![addr(2), addr(1)])
            );
            // After every address failed, the next open looks up again.
            cache.all_failed();
            let got = cache.addresses(t0 + Duration::from_secs(61), || Ok(vec![addr(3)]));
            assert_eq!(got, Ok(vec![addr(3)]));
            // Past the refresh age, a failed lookup keeps the old addresses and backs off.
            let late = t0 + Duration::from_secs(61) + DNS_REFRESH;
            let tries = std::cell::Cell::new(0);
            let mut failing = || {
                tries.set(tries.get() + 1);
                Err(std::io::Error::other("no"))
            };
            assert_eq!(cache.addresses(late, &mut failing), Ok(vec![addr(3)]));
            assert_eq!(
                cache.addresses(late + Duration::from_secs(1), &mut failing),
                Ok(vec![addr(3)])
            );
            assert_eq!(tries.get(), 1, "no lookup during the back-off");
            let _ = cache.addresses(late + LOOKUP_RETRY, &mut failing);
            assert_eq!(tries.get(), 2);
            // With no addresses at all, the open fails at once.
            let mut empty = DnsCache::new(None);
            assert_eq!(
                empty.addresses(t0, || Ok(Vec::new())),
                Err(transport("name lookup failed"))
            );
            // At most MAX_ADDRESSES are tried.
            let mut many = DnsCache::new(None);
            let got = many
                .addresses(t0, || Ok((1..=9).map(addr).collect()))
                .unwrap();
            assert_eq!(got.len(), MAX_ADDRESSES);
            // Fixed addresses need no lookup.
            let mut fixed = DnsCache::new(Some(vec![addr(7)]));
            assert_eq!(fixed.addresses(t0, || unreachable!()), Ok(vec![addr(7)]));
        }

        #[test]
        fn connector_budget_splits_the_deadline() {
            assert_eq!(
                try_budget(Duration::from_secs(4), 4),
                Some(Duration::from_secs(1))
            );
            assert_eq!(
                try_budget(Duration::from_secs(3), 1),
                Some(Duration::from_secs(3))
            );
            assert_eq!(try_budget(Duration::ZERO, 2), None);
        }

        /// A scripted in-memory stream: writes take at most `take` bytes and every other one
        /// returns `Ok(0)` or `WouldBlock`; reads return what the test queued, else
        /// `WouldBlock`, or `Ok(0)` once `eof` is set and nothing is queued.
        #[derive(Default)]
        struct Script {
            take: usize,
            eof: bool,
            stuck: bool,
            writes: usize,
            flushes: usize,
            sent: Vec<u8>,
            inbox: Vec<u8>,
            closed: bool,
        }

        struct Scripted(Arc<Mutex<Script>>);

        impl Read for Scripted {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let mut s = self.0.lock().unwrap();
                if s.inbox.is_empty() {
                    return if s.eof {
                        Ok(0)
                    } else {
                        Err(ErrorKind::WouldBlock.into())
                    };
                }
                let n = buf.len().min(s.inbox.len());
                buf[..n].copy_from_slice(&s.inbox[..n]);
                s.inbox.drain(..n);
                Ok(n)
            }
        }

        impl Write for Scripted {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                let mut s = self.0.lock().unwrap();
                s.writes += 1;
                if s.stuck {
                    return Err(ErrorKind::WouldBlock.into());
                }
                match s.writes % 3 {
                    0 => Ok(0),
                    1 => Err(ErrorKind::WouldBlock.into()),
                    _ => {
                        let n = buf.len().min(s.take);
                        s.sent.extend_from_slice(&buf[..n]);
                        Ok(n)
                    }
                }
            }

            fn flush(&mut self) -> std::io::Result<()> {
                let mut s = self.0.lock().unwrap();
                s.flushes += 1;
                if s.flushes == 1 {
                    return Err(ErrorKind::WouldBlock.into());
                }
                Ok(())
            }
        }

        impl Conn for Scripted {
            fn close(&mut self) {
                self.0.lock().unwrap().closed = true;
            }
        }

        fn scripted(
            script: Script,
        ) -> (GrpcWebTransport, GrpcWebDriver, Arc<Mutex<Script>>, Instant) {
            let (front, mut driver, _connector) =
                grpc_web(GrpcWebEndpoint::plain_loopback("127.0.0.1", 9)).unwrap();
            let script = Arc::new(Mutex::new(script));
            let t0 = step_clock();
            driver.adopt(Box::new(Scripted(Arc::clone(&script))), t0);
            (front, driver, script, t0)
        }

        #[test]
        fn partial_writes_are_never_offered_again() {
            let (mut front, mut driver, script, t0) = scripted(Script {
                take: 7,
                ..Script::default()
            });
            let deadline = t0 + Duration::from_secs(10);
            let call = front
                .start(
                    Method::Login,
                    Some(&[1, 2]),
                    b"hello there".to_vec(),
                    deadline,
                )
                .unwrap();
            let expected = grpc_web::encode_request(
                Method::Login.path(),
                "127.0.0.1:9",
                Some(&[1, 2]),
                Duration::from_secs(10),
                b"hello there",
            );
            // Partial Ok(n), Ok(0), WouldBlock and a flush that would block: many drives.
            for _ in 0..200 {
                driver.drive(t0);
                if script.lock().unwrap().flushes >= 2 {
                    break;
                }
            }
            assert_eq!(script.lock().unwrap().sent, &expected[..]);
            assert!(matches!(front.poll(call), CallPoll::Pending));
            script.lock().unwrap().inbox = grpc_web::encode_reply(&Ok(b"done".to_vec()));
            driver.drive(t0);
            assert_eq!(front.poll(call), CallPoll::Ready(Ok(b"done".to_vec())));
            assert!(!script.lock().unwrap().closed, "the connection is kept");
        }

        #[test]
        fn the_token_s_buffers_are_wiped_once_the_request_is_written() {
            let (mut front, mut driver, script, t0) = scripted(Script {
                take: 7,
                ..Script::default()
            });
            // An obviously fake token, not one the services issued.
            let token = [0xfa, 0x4e, 0x70, 0x4e];
            let expected = grpc_web::encode_request(
                Method::Login.path(),
                "127.0.0.1:9",
                Some(&token),
                Duration::from_secs(10),
                b"x",
            );
            crate::join::wipe_hook::watch(b"Bearer fa4e704e");
            let call = front
                .start(
                    Method::Login,
                    Some(&token),
                    b"x".to_vec(),
                    t0 + Duration::from_secs(10),
                )
                .unwrap();
            driver.drive(t0);
            // The header is wiped once the request is written; the request is still sending.
            assert_eq!(crate::join::wipe_hook::held(), ["header"]);
            // Partial writes and a flush that would block: many drives.
            for _ in 0..200 {
                driver.drive(t0);
                if script.lock().unwrap().flushes >= 2 {
                    break;
                }
            }
            assert_eq!(script.lock().unwrap().sent, &expected[..]);
            // Taken and flushed: the request buffer is wiped as the connection moves on to the reply.
            assert_eq!(crate::join::wipe_hook::held(), ["request"]);
            assert!(matches!(front.poll(call), CallPoll::Pending));
        }

        /// Starts a login on a scripted stream and drives until its request is written.
        fn login_sent() -> (
            GrpcWebTransport,
            GrpcWebDriver,
            Arc<Mutex<Script>>,
            Instant,
            CallId,
        ) {
            let (mut front, mut driver, script, t0) = scripted(Script {
                take: 64,
                ..Script::default()
            });
            let call = front
                .start(
                    Method::Login,
                    None,
                    b"x".to_vec(),
                    t0 + Duration::from_secs(10),
                )
                .unwrap();
            for _ in 0..200 {
                driver.drive(t0);
                if script.lock().unwrap().flushes >= 2 {
                    break;
                }
            }
            assert!(matches!(front.poll(call), CallPoll::Pending));
            (front, driver, script, t0, call)
        }

        // An obviously fake account token inside a Login reply, not one the services issued.
        const REPLY_TOKEN: &[u8] = b"fake-account-9e2b";

        #[test]
        fn a_login_reply_s_buffers_are_wiped_once_read() {
            let message = [b"login-reply:".as_slice(), REPLY_TOKEN].concat();
            let reply = grpc_web::encode_reply(&Ok(message.clone()));
            let at = reply
                .windows(REPLY_TOKEN.len())
                .position(|w| w == REPLY_TOKEN)
                .unwrap();
            // In one read, every buffer it passes through holds the whole token: the HTTP
            // reader's (wiped on drop), the body chunk it hands on, and the frame buffer where
            // the payload lay. Cut inside the token over two reads, both readers' buffers grow
            // and compact while holding part of it, and only the frame buffer ever holds it
            // whole. The payload itself is the caller's to wipe (ONLN-30).
            let one_read: &[&[u8]] = &[&reply];
            let two_reads: &[&[u8]] = &[&reply[..at + 5], &reply[at + 5..]];
            for (reads, sites) in [
                (one_read, &["body", "frame_taken", "reader"][..]),
                (two_reads, &["frame_taken"][..]),
            ] {
                let (mut front, mut driver, script, t0, call) = login_sent();
                crate::join::wipe_hook::watch(REPLY_TOKEN);
                for read in reads {
                    assert!(matches!(front.poll(call), CallPoll::Pending));
                    script.lock().unwrap().inbox = read.to_vec();
                    driver.drive(t0);
                }
                assert_eq!(
                    crate::join::wipe_hook::held(),
                    sites,
                    "{} reads",
                    reads.len()
                );
                assert_eq!(front.poll(call), CallPoll::Ready(Ok(message.clone())));
            }
        }

        #[test]
        fn a_login_reply_the_client_never_takes_is_wiped() {
            let message = [b"login-reply:".as_slice(), REPLY_TOKEN].concat();
            let reply = grpc_web::encode_reply(&Ok(message));
            // The reply lands and is kept for the client; it is then cancelled, expires past
            // its linger, or the transport is dropped, all without a poll (ONLN-32).
            for how in ["cancelled", "expired", "dropped"] {
                let (mut front, mut driver, script, t0, call) = login_sent();
                script.lock().unwrap().inbox = reply.clone();
                driver.drive(t0);
                crate::join::wipe_hook::watch(REPLY_TOKEN);
                match how {
                    "cancelled" => front.cancel(call),
                    "expired" => {
                        driver.drive(t0 + Duration::from_secs(10) + REPLY_LINGER * 2);
                        assert_eq!(
                            front.poll(call),
                            CallPoll::Ready(Err(OnlineError::Cancelled))
                        );
                    }
                    _ => drop((front, driver)),
                }
                assert_eq!(crate::join::wipe_hook::held(), ["reply"], "{how}");
            }
        }

        #[test]
        fn a_login_reply_cut_short_mid_frame_is_wiped() {
            let (mut front, mut driver, script, t0, call) = login_sent();
            let message = [b"login-reply:".as_slice(), REPLY_TOKEN, b":more"].concat();
            let reply = grpc_web::encode_reply(&Ok(message));
            let at = reply
                .windows(REPLY_TOKEN.len())
                .position(|w| w == REPLY_TOKEN)
                .unwrap();
            crate::join::wipe_hook::watch(REPLY_TOKEN);
            // The token arrives, the rest of the frame does not: the peer closes.
            {
                let mut s = script.lock().unwrap();
                s.inbox = reply[..at + REPLY_TOKEN.len() + 2].to_vec();
                s.eof = true;
            }
            driver.drive(t0);
            assert!(matches!(front.poll(call), CallPoll::Ready(Err(_))));
            // The frame buffer held the unfinished payload and is wiped on drop with the HTTP
            // reader's buffer.
            assert_eq!(crate::join::wipe_hook::held(), ["body", "frames", "reader"]);
        }

        #[test]
        fn a_login_request_body_is_wiped_once_encoded() {
            let (mut front, mut driver, _script, t0) = scripted(Script {
                take: 7,
                ..Script::default()
            });
            // An obviously fake platform token inside the encoded Login message (ONLN-30).
            let body = b"login:fake-platform-5c1d".to_vec();
            crate::join::wipe_hook::watch(b"fake-platform-5c1d");
            let call = front
                .start(Method::Login, None, body, t0 + Duration::from_secs(10))
                .unwrap();
            assert!(crate::join::wipe_hook::held().is_empty(), "still queued");
            driver.drive(t0);
            // Encoded into the request bytes: the framed copy (ONLN-28) and the queued body
            // are wiped at once.
            assert_eq!(crate::join::wipe_hook::held(), ["frame", "queued request"]);
            assert!(matches!(front.poll(call), CallPoll::Pending));
            // A call cancelled while still queued wipes its body too.
            let queued = front
                .start(
                    Method::Login,
                    None,
                    b"login:fake-platform-5c1d".to_vec(),
                    t0 + Duration::from_secs(10),
                )
                .unwrap();
            front.cancel(queued);
            assert_eq!(crate::join::wipe_hook::held(), ["queued request"]);
        }

        #[test]
        fn deadline_during_write() {
            let (mut front, mut driver, script, t0) = scripted(Script {
                stuck: true,
                ..Script::default()
            });
            let deadline = t0 + Duration::from_secs(1);
            let call = front
                .start(Method::Login, None, b"x".to_vec(), deadline)
                .unwrap();
            assert!(driver.drive(t0));
            assert!(script.lock().unwrap().writes > 0);
            assert!(matches!(front.poll(call), CallPoll::Pending));
            // Past the deadline the call is forgotten and its connection closed, half sent.
            assert!(!driver.drive(deadline + Duration::from_millis(1)));
            assert!(script.lock().unwrap().closed);
            assert_eq!(
                front.poll(call),
                CallPoll::Ready(Err(OnlineError::Cancelled))
            );
            assert!(!front.wants_drive());
        }

        #[test]
        fn deadline_during_read() {
            let (mut front, mut driver, script, t0) = scripted(Script {
                take: usize::MAX,
                ..Script::default()
            });
            let deadline = t0 + Duration::from_secs(1);
            let call = front
                .start(Method::Login, None, b"x".to_vec(), deadline)
                .unwrap();
            for _ in 0..10 {
                driver.drive(t0);
            }
            assert!(
                script.lock().unwrap().flushes >= 2,
                "the request is written"
            );
            // Half a reply: the head and part of the body.
            let reply = grpc_web::encode_reply(&Ok(b"a longer reply".to_vec()));
            let head_end = reply.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
            script.lock().unwrap().inbox = reply[..head_end + 3].to_vec();
            driver.drive(t0);
            assert!(script.lock().unwrap().inbox.is_empty());
            assert!(matches!(front.poll(call), CallPoll::Pending));
            // Past the deadline the call is forgotten and its connection closed, half read.
            assert!(!driver.drive(deadline + Duration::from_millis(1)));
            assert!(script.lock().unwrap().closed);
            assert_eq!(
                front.poll(call),
                CallPoll::Ready(Err(OnlineError::Cancelled))
            );
            assert!(!front.wants_drive());
        }

        #[test]
        fn grpc_timeout_counts_queue_time() {
            let (mut front, mut driver, script, t0) = scripted(Script {
                take: usize::MAX,
                ..Script::default()
            });
            let call = front
                .start(
                    Method::Login,
                    None,
                    Vec::new(),
                    t0 + Duration::from_secs(10),
                )
                .unwrap();
            // The driver first runs 4 s later: 6 s are left.
            let later = t0 + Duration::from_secs(4);
            for _ in 0..10 {
                driver.drive(later);
            }
            let sent = String::from_utf8_lossy(&script.lock().unwrap().sent).into_owned();
            assert!(sent.contains("grpc-timeout: 6000m\r\n"), "{sent}");
            front.cancel(call);
        }

        #[test]
        fn dropping_the_front_closes_every_connection() {
            let (front, mut driver, script, t0) = scripted(Script::default());
            assert!(front.wants_drive());
            drop(front);
            assert!(!driver.drive(t0));
            assert!(script.lock().unwrap().closed);
        }

        #[test]
        fn idle_connections_close_after_idle_close() {
            let (front, mut driver, script, t0) = scripted(Script::default());
            assert!(driver.drive(t0 + IDLE_CLOSE - Duration::from_millis(1)));
            assert!(!script.lock().unwrap().closed);
            assert!(!driver.drive(t0 + IDLE_CLOSE));
            assert!(script.lock().unwrap().closed);
            assert!(!front.wants_drive());
        }
    }
}
