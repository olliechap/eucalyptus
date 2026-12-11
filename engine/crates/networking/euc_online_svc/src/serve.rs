//! Running the services: gRPC with gRPC-Web on one port (engine processes speak gRPC-Web over
//! HTTP/1.1, ONLN-11), and `/healthz` on a second, plain HTTP port.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tonic::codegen::tokio_stream::Stream;
use tonic::transport::server::{Connected, TcpConnectInfo};

use crate::auth::Platforms;
use crate::service::{AccountsService, Authenticator, Clock, RequireAuth};
use crate::sessions::{RegionsService, SessionsService};
use crate::social::SocialService;
use crate::store::AccountStore;
use crate::wire::accounts_server::AccountsServer;
use crate::wire::parties_server::PartiesServer;
use crate::wire::regions_server::RegionsServer;
use crate::wire::sessions_server::SessionsServer;
use crate::wire::social_server::SocialServer;

/// The largest request `Accounts` decodes. A request between `PROFILE_BYTES_MAX` and this gets
/// the handler's `ResourceExhausted`; tonic cuts off anything larger before buffering it.
pub const MAX_DECODE_BYTES: usize = 128 * 1024;

/// The largest request `Parties` and `Social` decode. Their requests are tiny: the largest,
/// `GetPresence` with 64 ids, is about 1.2 KiB.
pub const MAX_SOCIAL_DECODE_BYTES: usize = 16 * 1024;

/// The settings key for [`ServeLimits::max_connections`].
pub const MAX_CONNECTIONS_KEY: &str = "online.max_connections";
/// The settings key for [`ServeLimits::idle_timeout`], in seconds.
pub const IDLE_TIMEOUT_KEY: &str = "online.idle_timeout_s";
/// The settings key for [`ServeLimits::call_timeout`], in seconds.
pub const CALL_TIMEOUT_KEY: &str = "online.call_timeout_s";
/// The settings key for [`ServeLimits::max_connection_age`], in seconds.
pub const CONNECTION_AGE_KEY: &str = "online.connection_age_s";

/// The settings key for [`ServeLimits::max_connections_per_source`] (ONLN-18).
pub const MAX_CONNECTIONS_PER_SOURCE_KEY: &str = "online.max_connections_per_source";
/// The settings key for [`ServeLimits::tls_handshake_timeout`], in seconds (ONLN-18).
pub const TLS_HANDSHAKE_TIMEOUT_KEY: &str = "online.tls_handshake_timeout_s";

/// The longest call timeout `online.call_timeout_s` allows.
pub const CALL_TIMEOUT_MAX_S: i64 = 60;

/// How many calls one connection has in flight; more wait their turn on it. A constant, not a
/// setting: it is tied to the SDK, whose HTTP/1 transport has one call in flight per
/// connection and opens at most 4 connections (`docs/game-engine/settings.md`, constants).
pub const CALLS_PER_CONNECTION: usize = 32;

/// How long a connection past its age has to finish its calls before it is cut. A constant,
/// not a setting: it must be at least the longest call timeout, so a call started just before
/// the age can finish (a test holds it to [`CALL_TIMEOUT_MAX_S`]).
pub const AGE_GRACE: Duration = Duration::from_secs(60);

/// How long the listener waits after an accept error (out of descriptors, for example) before
/// it accepts again, so the loop does not spin.
pub const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);

/// The descriptors the process keeps for itself beside `max_connections`: the listeners, the
/// health port, logs and files.
pub const DESCRIPTOR_MARGIN: u64 = 64;

/// How often, at most, the listener logs that it closed connections over the limit.
pub const OVER_LIMIT_LOG_EVERY: Duration = Duration::from_secs(60);

/// The limits on the gRPC server's connections (ONLN-02 review, N9; ONLN-16). The capacity and
/// the timeouts are the operator's (`online.max_connections`, `online.idle_timeout_s`,
/// `online.call_timeout_s`, `online.connection_age_s`, read by [`ServeLimits::from_settings`]);
/// the calls per connection and the age grace are constants.
///
/// Capacity: the default 1,024 connections serve at most 256 clients that each open the SDK's
/// 4 connections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServeLimits {
    /// The most connections open at once. One past it is accepted and closed at once, before
    /// a byte is read, so it costs no handler and no buffer.
    pub max_connections: usize,
    /// The most calls one connection has in flight: [`CALLS_PER_CONNECTION`].
    pub calls_per_connection: usize,
    /// A call that has not answered by then gets `Cancelled`.
    pub call_timeout: Duration,
    /// At this age a connection is shut down gracefully: HTTP/2 gets a GOAWAY, and HTTP/1
    /// answers the request it is reading with `connection: close`; the client opens another.
    /// Bounds how long one connection can hold its slot.
    pub max_connection_age: Duration,
    /// A connection still open this long after its age is cut: reads and writes fail. At least
    /// the call timeout, whatever it is set to. [`AGE_GRACE`]; tests shorten it.
    pub max_connection_age_grace: Duration,
    /// A connection that reads and writes nothing for this long is closed, and so is one whose
    /// write has waited this long for the peer to read. Above the engine client's own 30 s idle
    /// close (`euc_online::grpc_web_transport::IDLE_CLOSE`).
    pub idle_timeout: Duration,
    /// The most connections one source holds at once, its TLS handshakes included (ONLN-18):
    /// an IPv4 address, or an IPv6 /64 ([`SourceKey`]). One over it is closed as it is
    /// accepted. Behind an ingress every connection comes from the ingress's pods, so their
    /// upstream connections per pod must stay below it.
    pub max_connections_per_source: usize,
    /// A TLS handshake not finished by then is closed and its slots come back (ONLN-18).
    pub tls_handshake_timeout: Duration,
    /// The game's web origins, whose pages may call the services from a browser
    /// (`online.web_origins`, ONLN-26): [`crate::cors`]. Empty by default, so browser access
    /// is off.
    pub web_origins: crate::cors::WebOrigins,
}

impl ServeLimits {
    /// The limits from the game's saved `online.*` values: `get` returns a key's value. A key
    /// that is missing or out of range keeps its default.
    pub fn from_settings(get: impl Fn(&str) -> Option<i64>) -> Self {
        let d = Self::default();
        let read = |key: &str, min: i64, max: i64| get(key).filter(|v| (min..=max).contains(v));
        let secs = |key: &str, min: i64, max: i64, default: Duration| {
            read(key, min, max).map_or(default, |v| Duration::from_secs(v as u64))
        };
        Self {
            max_connections: read(MAX_CONNECTIONS_KEY, 16, 65_536)
                .map_or(d.max_connections, |v| v as usize),
            idle_timeout: secs(IDLE_TIMEOUT_KEY, 45, 600, d.idle_timeout),
            call_timeout: secs(CALL_TIMEOUT_KEY, 1, CALL_TIMEOUT_MAX_S, d.call_timeout),
            max_connection_age: secs(CONNECTION_AGE_KEY, 60, 86_400, d.max_connection_age),
            max_connections_per_source: read(MAX_CONNECTIONS_PER_SOURCE_KEY, 1, 65_536)
                .map_or(d.max_connections_per_source, |v| v as usize),
            tls_handshake_timeout: secs(TLS_HANDSHAKE_TIMEOUT_KEY, 2, 30, d.tls_handshake_timeout),
            ..d
        }
    }

    /// Refuses limits that cannot hold together: a per-source cap above the total.
    pub fn check(&self) -> Result<(), ServeError> {
        if self.max_connections_per_source > self.max_connections {
            return Err(ServeError::PerSourceOverTotal {
                per_source: self.max_connections_per_source,
                max: self.max_connections,
            });
        }
        Ok(())
    }

    /// How long after it opens a connection is cut: its age, then the grace, which is never
    /// shorter than the call timeout.
    pub fn hard_close_after(&self) -> Duration {
        self.max_connection_age + self.max_connection_age_grace.max(self.call_timeout)
    }
}

impl Default for ServeLimits {
    fn default() -> Self {
        Self {
            max_connections: 1024,
            calls_per_connection: CALLS_PER_CONNECTION,
            call_timeout: Duration::from_secs(10),
            max_connection_age: Duration::from_secs(30 * 60),
            max_connection_age_grace: AGE_GRACE,
            idle_timeout: Duration::from_secs(60),
            max_connections_per_source: 256,
            tls_handshake_timeout: Duration::from_secs(10),
            web_origins: crate::cors::WebOrigins::none(),
        }
    }
}

/// Why the services would not start for want of file descriptors, or `None` when they fit:
/// `limits` is the text of `/proc/self/limits`, whose "Max open files" soft limit must hold
/// `max_connections` and [`DESCRIPTOR_MARGIN`]. Text without that line passes. The
/// `online-accounts` process checks it at start; [`serve_grpc_with`] does not, so tests and
/// embedders on a machine with a low limit can still serve with lower limits.
pub fn check_descriptors(max_connections: usize, limits: &str) -> Option<ServeError> {
    let soft = limits
        .lines()
        .find_map(|line| line.strip_prefix("Max open files"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|soft| soft.parse::<u64>().ok())?;
    let need = max_connections as u64 + DESCRIPTOR_MARGIN;
    (need > soft).then_some(ServeError::Descriptors { need, soft })
}

/// Why the listener closed a connection as it accepted it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    /// `online.max_connections` are open.
    Full,
    /// Its source holds `online.max_connections_per_source`.
    Source,
    /// [`pending_handshakes`] handshakes are under way.
    Handshakes,
}

/// A source's key for the per-source cap (C10): an IPv4 address, an IPv6 /64, and an
/// IPv4-mapped IPv6 address as its IPv4 address; TRAN-14's key, counted exactly, not hashed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceKey {
    V4([u8; 4]),
    V6([u8; 8]),
}

impl SourceKey {
    pub fn of(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(v4) => Self::V4(v4.octets()),
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => Self::V4(v4.octets()),
                None => {
                    let o = v6.octets();
                    Self::V6([o[0], o[1], o[2], o[3], o[4], o[5], o[6], o[7]])
                }
            },
        }
    }
}

/// The most TLS handshakes under way at once, for `limits`: half of `online.max_connections`
/// (512 at the default), never below the per-source cap. At least half the slots stay for
/// connections that finished their handshake, so stalled handshakes from a few sources cannot
/// hold every slot for the whole handshake timeout. A constant rule, not a setting.
pub fn pending_handshakes(limits: &ServeLimits) -> usize {
    (limits.max_connections / 2)
        .max(limits.max_connections_per_source)
        .max(1)
}

/// What the listener counts: open connections, open connections per source, and handshakes
/// under way. Every count is given back by a guard's drop.
struct Gate {
    open: AtomicUsize,
    max: usize,
    sources: std::sync::Mutex<BTreeMap<SourceKey, usize>>,
    per_source: usize,
    pending: AtomicUsize,
    max_pending: usize,
}

impl Gate {
    fn new(limits: &ServeLimits) -> Arc<Self> {
        Arc::new(Self {
            open: AtomicUsize::new(0),
            max: limits.max_connections.max(1),
            sources: std::sync::Mutex::new(BTreeMap::new()),
            per_source: limits.max_connections_per_source.max(1),
            pending: AtomicUsize::new(0),
            max_pending: pending_handshakes(limits),
        })
    }

    fn sources(&self) -> std::sync::MutexGuard<'_, BTreeMap<SourceKey, usize>> {
        self.sources
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A slot for a connection from `ip`: one of `max`, then one of its source's.
    fn claim(self: &Arc<Self>, ip: IpAddr) -> Result<ConnSlot, Refusal> {
        if self.open.fetch_add(1, Ordering::AcqRel) >= self.max {
            self.open.fetch_sub(1, Ordering::AcqRel);
            return Err(Refusal::Full);
        }
        let slot = Slot(Arc::clone(self));
        let key = SourceKey::of(ip);
        let mut sources = self.sources();
        let count = sources.entry(key).or_insert(0);
        if *count >= self.per_source {
            drop(sources);
            drop(slot);
            return Err(Refusal::Source);
        }
        *count += 1;
        drop(sources);
        Ok(ConnSlot {
            _slot: slot,
            _source: SourceSlot {
                gate: Arc::clone(self),
                key,
            },
        })
    }

    /// One of the handshakes allowed under way.
    fn claim_pending(self: &Arc<Self>) -> Result<PendingSlot, Refusal> {
        if self.pending.fetch_add(1, Ordering::AcqRel) >= self.max_pending {
            self.pending.fetch_sub(1, Ordering::AcqRel);
            return Err(Refusal::Handshakes);
        }
        Ok(PendingSlot(Arc::clone(self)))
    }
}

/// A connection's slots: its share of `max` and of its source's cap.
struct ConnSlot {
    _slot: Slot,
    _source: SourceSlot,
}

struct SourceSlot {
    gate: Arc<Gate>,
    key: SourceKey,
}

impl Drop for SourceSlot {
    fn drop(&mut self) {
        let mut sources = self.gate.sources();
        if let Some(count) = sources.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                sources.remove(&self.key);
            }
        }
    }
}

struct PendingSlot(Arc<Gate>);

impl Drop for PendingSlot {
    fn drop(&mut self) {
        self.0.pending.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Logs the connections closed at accept at most once a [`OVER_LIMIT_LOG_EVERY`], with counts by
/// reason and no address.
struct RefusalLog {
    max: usize,
    per_source: usize,
    counts: [u64; 3],
    logged: Option<tokio::time::Instant>,
}

impl RefusalLog {
    fn refused(&mut self, why: Refusal) {
        self.counts[why as usize] += 1;
        let now = tokio::time::Instant::now();
        if self
            .logged
            .is_none_or(|at| now.duration_since(at) >= OVER_LIMIT_LOG_EVERY)
        {
            tracing::warn!(
                max = self.max,
                per_source = self.per_source,
                full = self.counts[0],
                source = self.counts[1],
                handshakes = self.counts[2],
                "connections over a limit were closed"
            );
            self.counts = [0; 3];
            self.logged = Some(now);
        }
    }
}

/// The listener's connections, as tonic takes them: a task accepts, claims the slots, finishes
/// any TLS handshake under its deadline on a task of its own, and sends each ready connection
/// here. One slow peer never stalls `accept`.
struct Incoming(tokio::sync::mpsc::Receiver<LimitedConn>);

impl Stream for Incoming {
    type Item = std::io::Result<LimitedConn>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx).map(|conn| conn.map(Ok))
    }
}

/// How many ready connections wait for tonic to take them.
const READY_QUEUE: usize = 64;

/// What the accept task needs.
struct Acceptor {
    gate: Arc<Gate>,
    tls: Option<euc_tls::AsyncTlsServer>,
    handshake_timeout: Duration,
    idle: Duration,
    hard_close_after: Duration,
    ready: tokio::sync::mpsc::Sender<LimitedConn>,
}

impl Acceptor {
    async fn run(self, listener: tokio::net::TcpListener) {
        let mut log = RefusalLog {
            max: self.gate.max,
            per_source: self.gate.per_source,
            counts: [0; 3],
            logged: None,
        };
        loop {
            let (tcp, peer) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(err) => {
                    // Out of descriptors, most likely: wait before the next accept.
                    tracing::debug!(%err, "accept failed");
                    tokio::time::sleep(ACCEPT_BACKOFF).await;
                    continue;
                }
            };
            // Past a limit the stream is dropped, which closes it before any byte is read.
            let slot = match self.gate.claim(peer.ip()) {
                Ok(slot) => slot,
                Err(why) => {
                    drop(tcp);
                    log.refused(why);
                    continue;
                }
            };
            let Some(tls) = self.tls.clone() else {
                let conn = self.conn(Io::Plain(tcp), slot);
                if self.ready.send(conn).await.is_err() {
                    return;
                }
                continue;
            };
            let pending = match self.gate.claim_pending() {
                Ok(pending) => pending,
                Err(why) => {
                    drop(tcp);
                    log.refused(why);
                    continue;
                }
            };
            let (timeout, ready) = (self.handshake_timeout, self.ready.clone());
            let (idle, hard) = (self.idle, self.hard_close_after);
            tokio::spawn(async move {
                // A timeout or a failed handshake drops the stream and gives every slot back.
                let Ok(Ok(stream)) = tokio::time::timeout(timeout, tls.accept(tcp)).await else {
                    return;
                };
                drop(pending);
                let _ = ready
                    .send(LimitedConn::new(
                        Io::Tls(Box::new(stream)),
                        slot,
                        idle,
                        hard,
                    ))
                    .await;
            });
        }
    }

    fn conn(&self, io: Io, slot: ConnSlot) -> LimitedConn {
        LimitedConn::new(io, slot, self.idle, self.hard_close_after)
    }
}

/// Aborts the accept task when the server returns.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A connection's stream: plain TCP on loopback, or TLS.
enum Io {
    Plain(tokio::net::TcpStream),
    Tls(Box<euc_tls::AsyncTlsStream>),
}

impl Io {
    fn tcp(&self) -> &tokio::net::TcpStream {
        match self {
            Io::Plain(tcp) => tcp,
            Io::Tls(tls) => tls.tcp(),
        }
    }
}

impl AsyncRead for Io {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Io::Plain(s) => Pin::new(s).poll_read(cx, buf),
            Io::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Io {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Io::Plain(s) => Pin::new(s).poll_write(cx, data),
            Io::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, data),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Io::Plain(s) => Pin::new(s).poll_flush(cx),
            Io::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Io::Plain(s) => Pin::new(s).poll_shutdown(cx),
            Io::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

/// One of the listener's `max` slots, given back when the connection is dropped.
struct Slot(Arc<Gate>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A connection that holds a slot. It reads end-of-stream once it has been idle for `idle`;
/// a write the peer has not taken for `idle` fails; and once `hard` fires, every read and write
/// fails, which ends the connection whatever its calls are doing.
struct LimitedConn {
    stream: Io,
    /// Held for the connection's life.
    _slot: ConnSlot,
    idle: Duration,
    deadline: Pin<Box<tokio::time::Sleep>>,
    hard: Pin<Box<tokio::time::Sleep>>,
    /// Set while a write or flush is waiting on the peer: when it fires, the write fails.
    write_stall: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl LimitedConn {
    fn new(stream: Io, slot: ConnSlot, idle: Duration, hard_close_after: Duration) -> Self {
        let now = tokio::time::Instant::now();
        Self {
            stream,
            _slot: slot,
            idle,
            deadline: Box::pin(tokio::time::sleep_until(now + idle)),
            hard: Box::pin(tokio::time::sleep_until(now + hard_close_after)),
            write_stall: None,
        }
    }

    fn touch(&mut self) {
        let at = tokio::time::Instant::now() + self.idle;
        self.deadline.as_mut().reset(at);
    }

    /// An error once the connection is past its age and grace.
    fn past_hard(&mut self, cx: &mut Context<'_>) -> Option<std::io::Error> {
        self.hard.as_mut().poll(cx).is_ready().then(|| {
            std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "connection past its age and grace",
            )
        })
    }

    /// Tracks a write's outcome: progress clears the stall, waiting starts or checks it.
    fn wrote<T>(
        &mut self,
        cx: &mut Context<'_>,
        result: Poll<std::io::Result<T>>,
    ) -> Poll<std::io::Result<T>> {
        match result {
            Poll::Ready(result) => {
                self.write_stall = None;
                Poll::Ready(result)
            }
            Poll::Pending => {
                let idle = self.idle;
                let stall = self
                    .write_stall
                    .get_or_insert_with(|| Box::pin(tokio::time::sleep(idle)));
                if stall.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "the peer took nothing for the idle time",
                    )));
                }
                Poll::Pending
            }
        }
    }
}

impl Connected for LimitedConn {
    type ConnectInfo = TcpConnectInfo;

    fn connect_info(&self) -> Self::ConnectInfo {
        self.stream.tcp().connect_info()
    }
}

impl AsyncRead for LimitedConn {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if let Some(err) = self.past_hard(cx) {
            return Poll::Ready(Err(err));
        }
        let before = buf.filled().len();
        match Pin::new(&mut self.stream).poll_read(cx, buf) {
            Poll::Ready(result) => {
                if buf.filled().len() > before {
                    self.touch();
                }
                Poll::Ready(result)
            }
            Poll::Pending => {
                // Nothing to read: once the idle time is up, the connection reads as closed.
                if self.deadline.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Ok(()));
                }
                Poll::Pending
            }
        }
    }
}

impl AsyncWrite for LimitedConn {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        if let Some(err) = self.past_hard(cx) {
            return Poll::Ready(Err(err));
        }
        let result = Pin::new(&mut self.stream).poll_write(cx, data);
        if matches!(result, Poll::Ready(Ok(n)) if n > 0) {
            self.touch();
        }
        self.wrote(cx, result)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        if let Some(err) = self.past_hard(cx) {
            return Poll::Ready(Err(err));
        }
        let result = Pin::new(&mut self.stream).poll_flush(cx);
        self.wrote(cx, result)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// Why the services would not start.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error("dev sign-in listens only on loopback, but {0} is not")]
    DevNotLoopback(SocketAddr),
    #[error("plain gRPC listens only on loopback, but {0} is not: give --tls-cert and --tls-key")]
    PlainNotLoopback(SocketAddr),
    #[error(
        "online.max_connections_per_source ({per_source}) is above online.max_connections ({max})"
    )]
    PerSourceOverTotal { per_source: usize, max: usize },
    #[error(
        "online.max_connections needs {need} file descriptors, but the soft limit is {soft}: \
         raise it (ulimit -n {need}) or lower online.max_connections"
    )]
    Descriptors { need: u64, soft: u64 },
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Transport(#[from] tonic::transport::Error),
}

/// Whether an address is loopback: `127.0.0.0/8`, `::1`, or IPv4-mapped loopback. `0.0.0.0`
/// and `::` are not.
pub fn is_loopback(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

/// Refuses dev sign-in unless every address the services listen on is loopback.
pub fn check_dev_binds(platforms: &Platforms, binds: &[SocketAddr]) -> Result<(), ServeError> {
    if !platforms.dev_on() {
        return Ok(());
    }
    match binds.iter().find(|a| !is_loopback(a.ip())) {
        Some(addr) => Err(ServeError::DevNotLoopback(*addr)),
        None => Ok(()),
    }
}

/// The gRPC paths of `Accounts` a caller reaches without an auth token: only `Login`.
pub const ACCOUNTS_OPEN: &[&str] = &[euc_online::wire::accounts::LOGIN];

/// The accounts service as tonic serves it: the generated server with the decode limit, behind
/// the authenticator, which refuses every call but `Login` without a live token before its
/// body is decoded.
pub fn accounts(
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
    platforms: Platforms,
) -> RequireAuth<AccountsServer<AccountsService>> {
    let auth = Authenticator::new(store.clone(), clock.clone());
    let server = AccountsServer::new(AccountsService::new(store, clock, platforms))
        .max_decoding_message_size(MAX_DECODE_BYTES);
    auth.require(server, ACCOUNTS_OPEN)
}

/// The gRPC paths of `Parties` open without an auth token: none.
pub const PARTIES_OPEN: &[&str] = &[];
/// The gRPC paths of `Social` open without an auth token: none.
pub const SOCIAL_OPEN: &[&str] = &[];

/// The parties service (ONLN-03) as tonic serves it: the generated server with the social
/// decode limit, behind the authenticator. No path is open.
pub fn parties(
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
) -> RequireAuth<PartiesServer<SocialService>> {
    let auth = Authenticator::new(store.clone(), clock.clone());
    let server = PartiesServer::new(SocialService::new(store, clock))
        .max_decoding_message_size(MAX_SOCIAL_DECODE_BYTES);
    auth.require(server, PARTIES_OPEN)
}

/// The social service (ONLN-03: presence and block lists; friends from ONLN-14) as tonic serves
/// it: the generated server with the social decode limit, behind the authenticator. No path is
/// open.
pub fn social(
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
) -> RequireAuth<SocialServer<SocialService>> {
    let auth = Authenticator::new(store.clone(), clock.clone());
    let server = SocialServer::new(SocialService::new(store, clock))
        .max_decoding_message_size(MAX_SOCIAL_DECODE_BYTES);
    auth.require(server, SOCIAL_OPEN)
}

/// The gRPC paths of `Sessions` open without an auth token: none.
pub const SESSIONS_OPEN: &[&str] = &[];

/// The sessions service (ONLN-04) as tonic serves it: the generated server with the social
/// decode limit, behind the authenticator. No path is open.
pub fn sessions(
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
) -> RequireAuth<SessionsServer<SessionsService>> {
    let auth = Authenticator::new(store.clone(), clock.clone());
    let server = SessionsServer::new(SessionsService::new(store, clock))
        .max_decoding_message_size(MAX_SOCIAL_DECODE_BYTES);
    auth.require(server, SESSIONS_OPEN)
}

/// The gRPC paths of `Regions` open without an auth token: none.
pub const REGIONS_OPEN: &[&str] = &[];

/// The regions service (ONLN-15) as tonic serves it: the generated server with the social
/// decode limit, behind the authenticator. No path is open.
pub fn regions(
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
) -> RequireAuth<RegionsServer<RegionsService>> {
    let auth = Authenticator::new(store.clone(), clock.clone());
    let server = RegionsServer::new(RegionsService::new(store, clock))
        .max_decoding_message_size(MAX_SOCIAL_DECODE_BYTES);
    auth.require(server, REGIONS_OPEN)
}

/// Serves gRPC and gRPC-Web on `grpc` until `shutdown` resolves: `Accounts`, `Parties`,
/// `Social`, `Sessions` and `Regions`, over one store.
pub async fn serve_grpc(
    grpc: tokio::net::TcpListener,
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
    platforms: Platforms,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<(), ServeError> {
    serve_grpc_with(
        grpc,
        store,
        clock,
        platforms,
        ServeLimits::default(),
        shutdown,
    )
    .await
}

/// [`serve_grpc`] with the connection limits given: plain gRPC, so `grpc` must be a loopback
/// address (ONLN-18, C8).
pub async fn serve_grpc_with(
    grpc: tokio::net::TcpListener,
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
    platforms: Platforms,
    limits: ServeLimits,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<(), ServeError> {
    serve(grpc, store, clock, platforms, limits, None, shutdown).await
}

/// [`serve_grpc_with`] over TLS with `tls`'s pair, on any address (ONLN-18): every connection
/// claims its slot and its source's, then finishes its handshake within
/// `limits.tls_handshake_timeout` before tonic sees it.
pub async fn serve_grpc_tls(
    grpc: tokio::net::TcpListener,
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
    platforms: Platforms,
    limits: ServeLimits,
    tls: euc_tls::AsyncTlsServer,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<(), ServeError> {
    serve(grpc, store, clock, platforms, limits, Some(tls), shutdown).await
}

async fn serve(
    grpc: tokio::net::TcpListener,
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
    platforms: Platforms,
    limits: ServeLimits,
    tls: Option<euc_tls::AsyncTlsServer>,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<(), ServeError> {
    let local = grpc.local_addr()?;
    check_dev_binds(&platforms, &[local])?;
    if tls.is_none() && !is_loopback(local.ip()) {
        return Err(ServeError::PlainNotLoopback(local));
    }
    limits.check()?;
    if platforms.dev_on() {
        tracing::warn!(local = %local, "dev sign-in is on: a tools build is listening");
    }
    let (ready, incoming) = tokio::sync::mpsc::channel(READY_QUEUE);
    let acceptor = Acceptor {
        gate: Gate::new(&limits),
        tls,
        handshake_timeout: limits.tls_handshake_timeout,
        idle: limits.idle_timeout,
        hard_close_after: limits.hard_close_after(),
        ready,
    };
    let _accepting = AbortOnDrop(tokio::spawn(acceptor.run(grpc)));
    // Tonic shuts a connection down gracefully at its age (no grace given to tonic: with one,
    // tonic 0.14 drops the connection at age + grace and never shuts it down gracefully).
    // `LimitedConn` cuts it at age + grace.
    tonic::transport::Server::builder()
        .concurrency_limit_per_connection(limits.calls_per_connection.max(1))
        .timeout(limits.call_timeout)
        .max_connection_age(limits.max_connection_age)
        .accept_http1(true)
        // Outside gRPC-Web, so it answers a browser's preflight (ONLN-26).
        .layer(crate::cors::CorsLayer::new(limits.web_origins.clone()))
        .layer(tonic_web::GrpcWebLayer::new())
        .add_service(accounts(store.clone(), clock.clone(), platforms))
        .add_service(parties(store.clone(), clock.clone()))
        .add_service(social(store.clone(), clock.clone()))
        .add_service(sessions(store.clone(), clock.clone()))
        .add_service(regions(store, clock))
        .serve_with_incoming_shutdown(Incoming(incoming), shutdown)
        .await?;
    Ok(())
}

/// Serves `GET /healthz` on `health` until `shutdown` resolves. The body says only whether
/// dev sign-in is on, so a deploy check can refuse an instance that says it is.
pub async fn serve_health(
    health: tokio::net::TcpListener,
    dev_on: bool,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<(), ServeError> {
    serve_health_with(health, dev_on, None, shutdown).await
}

/// [`serve_health`], with the fleet API's last self-check (ONLN-18, D1) as a second line,
/// `fleet_api: ok`, `unreachable`, `refused` or `unchecked`. It is information only: the status
/// is 200 whatever it says, so a flapping API never fails a liveness or readiness probe.
pub async fn serve_health_with(
    health: tokio::net::TcpListener,
    dev_on: bool,
    fleet: Option<crate::fleet::FleetApiHealth>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<(), ServeError> {
    let first = if dev_on { "ok dev-sign-in" } else { "ok" };
    let app = axum::Router::new().route(
        "/healthz",
        axum::routing::get(move || {
            let fleet = fleet.clone();
            async move {
                match fleet {
                    Some(fleet) => format!("{first}\nfleet_api: {}", fleet.get().as_str()),
                    None => first.to_string(),
                }
            }
        }),
    );
    axum::serve(health, app)
        .with_graceful_shutdown(shutdown)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// C10: IPv4 exact, IPv6 by /64, and an IPv4-mapped address as its IPv4 address.
    #[test]
    fn source_keys_group_a_slash_64_and_map_ipv4() {
        let key = |s: &str| SourceKey::of(s.parse().unwrap());
        assert_eq!(key("10.0.0.1"), SourceKey::V4([10, 0, 0, 1]));
        assert_ne!(key("10.0.0.1"), key("10.0.0.2"));
        assert_eq!(key("::ffff:10.0.0.1"), key("10.0.0.1"));
        assert_eq!(key("2001:db8:1:2::1"), key("2001:db8:1:2:ffff::9"));
        assert_ne!(key("2001:db8:1:2::1"), key("2001:db8:1:3::1"));
    }

    #[test]
    fn the_new_limits_read_their_settings_in_range() {
        let get = |pairs: &'static [(&'static str, i64)]| {
            move |k: &str| pairs.iter().find(|(key, _)| *key == k).map(|(_, v)| *v)
        };
        let d = ServeLimits::default();
        assert_eq!(d.max_connections_per_source, 256);
        assert_eq!(d.tls_handshake_timeout, Duration::from_secs(10));
        let l = ServeLimits::from_settings(get(&[
            (MAX_CONNECTIONS_PER_SOURCE_KEY, 64),
            (TLS_HANDSHAKE_TIMEOUT_KEY, 30),
        ]));
        assert_eq!(l.max_connections_per_source, 64);
        assert_eq!(l.tls_handshake_timeout, Duration::from_secs(30));
        for (per, hs) in [(0, 1), (65_537, 31)] {
            let l = ServeLimits::from_settings(get(if per == 0 {
                &[
                    (MAX_CONNECTIONS_PER_SOURCE_KEY, 0),
                    (TLS_HANDSHAKE_TIMEOUT_KEY, 1),
                ]
            } else {
                &[
                    (MAX_CONNECTIONS_PER_SOURCE_KEY, 65_537),
                    (TLS_HANDSHAKE_TIMEOUT_KEY, 31),
                ]
            }));
            assert_eq!(l.max_connections_per_source, 256, "{per} keeps the default");
            assert_eq!(
                l.tls_handshake_timeout,
                Duration::from_secs(10),
                "{hs} keeps the default"
            );
        }
        assert!(ServeLimits {
            max_connections_per_source: 1025,
            ..d.clone()
        }
        .check()
        .is_err());
        assert!(d.check().is_ok());
    }

    #[test]
    fn loopback_is_only_loopback() {
        for yes in ["127.0.0.1", "127.9.9.9", "::1", "::ffff:127.0.0.1"] {
            assert!(is_loopback(yes.parse().unwrap()), "{yes}");
        }
        for no in [
            "0.0.0.0",
            "::",
            "10.0.0.1",
            "192.168.1.1",
            "::ffff:10.0.0.1",
            "fe80::1",
        ] {
            assert!(!is_loopback(no.parse().unwrap()), "{no}");
        }
    }
}
