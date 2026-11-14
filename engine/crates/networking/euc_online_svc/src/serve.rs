//! Running the services: gRPC with gRPC-Web on one port (engine processes speak gRPC-Web over
//! HTTP/1.1, ONLN-11), and `/healthz` on a second, plain HTTP port.

use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tonic::codegen::tokio_stream::Stream;
use tonic::transport::server::{Connected, TcpConnectInfo, TcpIncoming};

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

/// The limits on the gRPC server's connections (ONLN-02 review, N9; ONLN-16). Constants in the
/// code, like the invite and read buckets: a deployment changes them with the binary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServeLimits {
    /// The most connections open at once. One past it is accepted and closed at once, before
    /// a byte is read, so it costs no handler and no buffer.
    pub max_connections: usize,
    /// The most calls one connection has in flight; more wait their turn on it.
    pub calls_per_connection: usize,
    /// A call that has not answered by then gets `Cancelled`.
    pub call_timeout: Duration,
    /// A connection is closed this long after it opened, after the grace below; the client
    /// opens another. Bounds how long one connection can hold its slot.
    pub max_connection_age: Duration,
    /// How long calls in flight on a connection past its age may finish.
    pub max_connection_age_grace: Duration,
    /// A connection that reads and writes nothing for this long is closed. Above the engine
    /// client's own 30 s idle close (`euc_online::grpc_web_transport::IDLE_CLOSE`).
    pub idle_timeout: Duration,
}

impl Default for ServeLimits {
    fn default() -> Self {
        Self {
            max_connections: 1024,
            calls_per_connection: 32,
            call_timeout: Duration::from_secs(10),
            max_connection_age: Duration::from_secs(30 * 60),
            max_connection_age_grace: Duration::from_secs(30),
            idle_timeout: Duration::from_secs(60),
        }
    }
}

/// The listener's connections, at most `max` open at once: one over the limit is closed as it
/// is accepted. Each one it yields closes itself after `idle` with no bytes either way.
struct LimitedIncoming {
    inner: TcpIncoming,
    open: Arc<AtomicUsize>,
    max: usize,
    idle: Duration,
}

impl Stream for LimitedIncoming {
    type Item = std::io::Result<LimitedConn>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            let stream = match Pin::new(&mut self.inner).poll_next(cx) {
                Poll::Ready(Some(Ok(stream))) => stream,
                Poll::Ready(Some(Err(err))) => return Poll::Ready(Some(Err(err))),
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Pending => return Poll::Pending,
            };
            // Claim a slot; past the limit the stream is dropped, which closes it.
            let open = self.open.fetch_add(1, Ordering::AcqRel);
            if open >= self.max {
                self.open.fetch_sub(1, Ordering::AcqRel);
                tracing::warn!(max = self.max, "a connection over the limit was closed");
                drop(stream);
                continue;
            }
            let idle = self.idle;
            return Poll::Ready(Some(Ok(LimitedConn {
                stream,
                _slot: Slot(Arc::clone(&self.open)),
                idle,
                deadline: Box::pin(tokio::time::sleep(idle)),
            })));
        }
    }
}

/// One slot of [`LimitedIncoming`]'s count, given back when the connection is dropped.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A connection that holds a slot and reads end-of-stream once it has been idle for `idle`.
struct LimitedConn {
    stream: tokio::net::TcpStream,
    /// Held for the connection's life.
    _slot: Slot,
    idle: Duration,
    deadline: Pin<Box<tokio::time::Sleep>>,
}

impl LimitedConn {
    fn touch(&mut self) {
        let at = tokio::time::Instant::now() + self.idle;
        self.deadline.as_mut().reset(at);
    }
}

impl Connected for LimitedConn {
    type ConnectInfo = TcpConnectInfo;

    fn connect_info(&self) -> Self::ConnectInfo {
        self.stream.connect_info()
    }
}

impl AsyncRead for LimitedConn {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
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
        let result = Pin::new(&mut self.stream).poll_write(cx, data);
        if matches!(result, Poll::Ready(Ok(n)) if n > 0) {
            self.touch();
        }
        result
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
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

/// [`serve_grpc`] with the connection limits given.
pub async fn serve_grpc_with(
    grpc: tokio::net::TcpListener,
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
    platforms: Platforms,
    limits: ServeLimits,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<(), ServeError> {
    let local = grpc.local_addr()?;
    check_dev_binds(&platforms, &[local])?;
    if platforms.dev_on() {
        tracing::warn!("dev sign-in is on: a tools build listening on {local}");
    }
    let incoming = LimitedIncoming {
        inner: TcpIncoming::from(grpc),
        open: Arc::new(AtomicUsize::new(0)),
        max: limits.max_connections.max(1),
        idle: limits.idle_timeout,
    };
    tonic::transport::Server::builder()
        .concurrency_limit_per_connection(limits.calls_per_connection.max(1))
        .timeout(limits.call_timeout)
        .max_connection_age(limits.max_connection_age)
        .max_connection_age_grace(limits.max_connection_age_grace)
        .accept_http1(true)
        .layer(tonic_web::GrpcWebLayer::new())
        .add_service(accounts(store.clone(), clock.clone(), platforms))
        .add_service(parties(store.clone(), clock.clone()))
        .add_service(social(store.clone(), clock.clone()))
        .add_service(sessions(store.clone(), clock.clone()))
        .add_service(regions(store, clock))
        .serve_with_incoming_shutdown(incoming, shutdown)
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
    let body = if dev_on { "ok dev-sign-in" } else { "ok" };
    let app =
        axum::Router::new().route("/healthz", axum::routing::get(move || async move { body }));
    axum::serve(health, app)
        .with_graceful_shutdown(shutdown)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
