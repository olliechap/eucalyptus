//! Running the services: gRPC with gRPC-Web on one port (engine processes speak gRPC-Web over
//! HTTP/1.1, ONLN-11), and `/healthz` on a second, plain HTTP port.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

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
    let auth = Authenticator::new(store.clone(), clock);
    let server = RegionsServer::new(RegionsService::new(store))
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
    let local = grpc.local_addr()?;
    check_dev_binds(&platforms, &[local])?;
    if platforms.dev_on() {
        tracing::warn!("dev sign-in is on: a tools build listening on {local}");
    }
    tonic::transport::Server::builder()
        .accept_http1(true)
        .layer(tonic_web::GrpcWebLayer::new())
        .add_service(accounts(store.clone(), clock.clone(), platforms))
        .add_service(parties(store.clone(), clock.clone()))
        .add_service(social(store.clone(), clock.clone()))
        .add_service(sessions(store.clone(), clock.clone()))
        .add_service(regions(store, clock))
        .serve_with_incoming_shutdown(tonic::transport::server::TcpIncoming::from(grpc), shutdown)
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
