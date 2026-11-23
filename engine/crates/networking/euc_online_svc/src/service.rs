//! The `Accounts` service: the generated trait over an [`AccountStore`], the interceptor that
//! authenticates calls, and the mapping from store errors to gRPC statuses. A status message
//! never holds a token, key, name, platform account or telemetry id.

use std::sync::Arc;

use euc_online::{wire, AccountId, Budget, Method};
use tonic::codegen::{http, Service};
use tonic::{Request, Response, Status};

use crate::auth::{Platforms, Resolved};
use crate::store::{AccountStore, StoreError};
use crate::wire::accounts_server::Accounts;

/// The time the service runs on. Injected, so expiry tests do not sleep.
pub trait Clock: Send + Sync + 'static {
    /// Unix time in milliseconds.
    fn now_ms(&self) -> u64;
    fn now_s(&self) -> u64 {
        self.now_ms() / 1000
    }
}

/// The system clock.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        // A service runs on wall-clock time: token expiry and write stamps, no simulation.
        #[allow(clippy::disallowed_methods)]
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// A clock a test sets.
#[derive(Clone, Default)]
pub struct ManualClock(Arc<std::sync::atomic::AtomicU64>);

impl ManualClock {
    pub fn at_ms(ms: u64) -> Self {
        Self(Arc::new(ms.into()))
    }

    pub fn set_ms(&self, ms: u64) {
        self.0.store(ms, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn advance_s(&self, s: u64) {
        self.0
            .fetch_add(s * 1000, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// The one message every sign-in refusal gets.
const SIGN_IN_REFUSED: &str = "sign-in refused";
/// The one message every authentication failure gets.
const NOT_AUTHENTICATED: &str = "not signed in";

/// The account a call is for, which the interceptor put in the request's extensions.
#[derive(Clone, Copy, Debug)]
pub struct Caller(pub AccountId);

/// The audit log target: one line per export and deletion, holding the account id, the
/// operation and the time; never a token or a telemetry id. Durable audit storage comes with
/// persistence.
pub const AUDIT_TARGET: &str = "euc_online_svc::audit";

pub(crate) fn store_status(err: StoreError) -> Status {
    match err {
        StoreError::Unauthenticated => Status::unauthenticated(NOT_AUTHENTICATED),
        StoreError::StaleRevision => Status::aborted("stale revision; read and write again"),
        StoreError::TooLarge => Status::resource_exhausted("profile bytes over the cap"),
        StoreError::Internal => Status::internal("internal error"),
        StoreError::SessionsOff => Status::unavailable("private sessions are off"),
    }
}

/// Authenticates calls before anything decodes them, and fails closed: a call to any path but
/// the service's open ones (`Login`) needs `authorization: Bearer <64 lowercase hex>` naming a
/// live token, or it is answered `Unauthenticated` before its body is read (#296 review, N5).
/// The [`Caller`] goes in the request's extensions, and the header is always removed, so no
/// handler and no `Debug` of the request can print it. Shared by every service over the one
/// store (ONLN-03 on): wrap each generated server with [`Authenticator::require`].
///
/// Every admitted call is then charged to the caller's bucket for its [`Method::budget`]
/// (ONLN-17), before it is decoded: the `Accounts` reads to the read bucket, every write to the
/// write bucket and `ExportAccount` to its own. The reads in [`CHARGED_IN_HANDLER`] are left to
/// their handlers, which charge the same read bucket under the read's own lock (ONLN-16), so no
/// read is charged twice. A path that names no method is charged as a write: it fails closed.
#[derive(Clone)]
pub struct Authenticator {
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
}

impl Authenticator {
    pub fn new(store: Arc<dyn AccountStore>, clock: Arc<dyn Clock>) -> Self {
        Self { store, clock }
    }

    /// Checks one request in place. `open` lists the gRPC paths that need no token.
    pub fn check<B>(&self, request: &mut http::Request<B>, open: &[&str]) -> Result<(), Status> {
        let value = request.headers_mut().remove(http::header::AUTHORIZATION);
        if open.contains(&request.uri().path()) {
            return Ok(());
        }
        let token = value
            .as_ref()
            .and_then(|v| bearer(v.as_bytes()))
            .ok_or_else(|| Status::unauthenticated(NOT_AUTHENTICATED))?;
        let account = self
            .store
            .authenticate(&token, self.clock.now_s())
            .map_err(store_status)?;
        self.charge(account, request.uri().path())?;
        request.extensions_mut().insert(Caller(account));
        request.extensions_mut().insert(Charged);
        Ok(())
    }

    /// Charges a call to `path` to `account`'s bucket for it (ONLN-17).
    fn charge(&self, account: AccountId, path: &str) -> Result<(), Status> {
        let method = Method::from_path(path);
        let budget = method.map_or(Budget::Write, Method::budget);
        let now_s = self.clock.now_s();
        let mut out = None;
        self.store
            .social(account, &mut |social, _| {
                out = Some(social.charge_budget(account, budget, now_s));
            })
            .map_err(store_status)?;
        out.ok_or_else(|| Status::internal("internal error"))?
            .map_err(|err| Status::new(tonic::Code::from(err.code() as i32), err.message()))
    }

    /// `inner` behind this authenticator, with `open` the paths that need no token.
    pub fn require<S>(&self, inner: S, open: &'static [&'static str]) -> RequireAuth<S> {
        RequireAuth {
            auth: self.clone(),
            open,
            inner,
        }
    }
}

/// The reads whose handlers charge the caller's read bucket themselves (ONLN-16) when the call
/// did not come through the [`Authenticator`]. Through it, every authenticated call is charged
/// before its body is decoded (ONLN-17, PR #630 review S1), so a body that fails to decode or a
/// bad id is charged too, and the handler does not charge it again.
pub const CHARGED_IN_HANDLER: [Method; 6] = [
    Method::GetParty,
    Method::ListInvites,
    Method::GetPresence,
    Method::ListBlocked,
    Method::GetSession,
    Method::ListRegions,
];

/// Reads `Bearer <64 lowercase hex>` into the token's bytes.
fn bearer(value: &[u8]) -> Option<[u8; 32]> {
    let hex = value.strip_prefix(b"Bearer ")?;
    if hex.len() != 64 {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; 32];
    for (i, pair) in hex.as_chunks::<2>().0.iter().enumerate() {
        out[i] = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(out)
}

/// A generated server behind an [`Authenticator`].
#[derive(Clone)]
pub struct RequireAuth<S> {
    auth: Authenticator,
    open: &'static [&'static str],
    inner: S,
}

impl<S: tonic::server::NamedService> tonic::server::NamedService for RequireAuth<S> {
    const NAME: &'static str = S::NAME;
}

type BoxFuture<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'static>>;

impl<S, B> Service<http::Request<B>> for RequireAuth<S>
where
    S: Service<
            http::Request<B>,
            Response = http::Response<tonic::body::Body>,
            Error = std::convert::Infallible,
        > + Clone
        + Send
        + 'static,
    S::Future: Send + 'static,
    B: Send + 'static,
{
    type Response = http::Response<tonic::body::Body>;
    type Error = std::convert::Infallible;
    type Future = BoxFuture<Result<Self::Response, Self::Error>>;

    fn poll_ready(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut request: http::Request<B>) -> Self::Future {
        if let Err(status) = self.auth.check(&mut request, self.open) {
            return Box::pin(std::future::ready(Ok(status.into_http())));
        }
        // The inner service was made ready; take it and leave a clone for the next call.
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);
        Box::pin(inner.call(request))
    }
}

/// Marks a request the [`Authenticator`] has charged to its caller's budget (ONLN-17).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Charged;

/// Whether the call was charged before it reached its handler: a handler-charged read charges
/// only when it was not.
pub(crate) fn charged<T>(request: &Request<T>) -> bool {
    request.extensions().get::<Charged>().is_some()
}

pub(crate) fn caller<T>(request: &Request<T>) -> Result<AccountId, Status> {
    request
        .extensions()
        .get::<Caller>()
        .map(|c| c.0)
        .ok_or_else(|| Status::unauthenticated(NOT_AUTHENTICATED))
}

/// The accounts service.
pub struct AccountsService {
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
    platforms: Platforms,
}

impl AccountsService {
    pub fn new(store: Arc<dyn AccountStore>, clock: Arc<dyn Clock>, platforms: Platforms) -> Self {
        Self {
            store,
            clock,
            platforms,
        }
    }
}

#[tonic::async_trait]
impl Accounts for AccountsService {
    async fn login(
        &self,
        request: Request<wire::LoginRequest>,
    ) -> Result<Response<wire::LoginResponse>, Status> {
        let request = request.into_inner();
        let now_s = self.clock.now_s();
        let identity = match self.platforms.resolve(&request.platform) {
            Resolved::On(auth) => auth
                .verify(&request.token, now_s)
                .map_err(|_| Status::unauthenticated(SIGN_IN_REFUSED))?,
            Resolved::Off => return Err(Status::unauthenticated(SIGN_IN_REFUSED)),
            Resolved::Unknown => return Err(Status::invalid_argument("unknown platform")),
        };
        let login = self.store.login(&identity, now_s).map_err(store_status)?;
        Ok(Response::new(wire::LoginResponse {
            profile: Some((&login.profile).into()),
            auth_token: login.auth_token.to_vec(),
            telemetry_id: login.telemetry_id,
            residency_region: login.residency_region,
        }))
    }

    async fn get_profile(
        &self,
        request: Request<wire::GetProfileRequest>,
    ) -> Result<Response<wire::GetProfileResponse>, Status> {
        let account = caller(&request)?;
        let profile = self.store.profile(account).map_err(store_status)?;
        Ok(Response::new(wire::GetProfileResponse {
            profile: Some((&profile).into()),
        }))
    }

    async fn get_profile_bytes(
        &self,
        request: Request<wire::GetProfileBytesRequest>,
    ) -> Result<Response<wire::GetProfileBytesResponse>, Status> {
        let account = caller(&request)?;
        let bytes = self.store.profile_bytes(account).map_err(store_status)?;
        Ok(Response::new(wire::GetProfileBytesResponse {
            profile_bytes: Some((&bytes).into()),
        }))
    }

    async fn put_profile_bytes(
        &self,
        request: Request<wire::PutProfileBytesRequest>,
    ) -> Result<Response<wire::PutProfileBytesResponse>, Status> {
        let account = caller(&request)?;
        let request = request.into_inner();
        let written = self
            .store
            .put_profile_bytes(
                account,
                request.data,
                request.expected_revision,
                self.clock.now_ms(),
            )
            .map_err(store_status)?;
        Ok(Response::new(wire::PutProfileBytesResponse {
            profile_bytes: Some((&written).into()),
        }))
    }

    async fn export_account(
        &self,
        request: Request<wire::ExportAccountRequest>,
    ) -> Result<Response<wire::AccountExport>, Status> {
        let account = caller(&request)?;
        let export = self
            .store
            .export(account, self.clock.now_s())
            .map_err(store_status)?;
        tracing::info!(
            target: AUDIT_TARGET,
            account = %format_args!("{:032x}", account.0),
            op = "export",
            at_s = self.clock.now_s(),
        );
        Ok(Response::new(wire::AccountExport {
            profile: Some((&export.profile).into()),
            profile_bytes: Some((&export.profile_bytes).into()),
            telemetry_id: export.telemetry_id,
            social: Some((&export.social).into()),
            residency_region: export.residency_region,
            session: export.session.as_ref().map(Into::into),
        }))
    }

    async fn delete_account(
        &self,
        request: Request<wire::DeleteAccountRequest>,
    ) -> Result<Response<wire::DeleteAccountResponse>, Status> {
        let account = caller(&request)?;
        let confirm = euc_online::id128_from_wire(&request.get_ref().confirm_account, "account")
            .map_err(|_| Status::invalid_argument("confirm_account is not the caller's account"))?;
        if confirm != account.0 {
            return Err(Status::invalid_argument(
                "confirm_account is not the caller's account",
            ));
        }
        let now_s = self.clock.now_s();
        self.store.delete(account, now_s).map_err(store_status)?;
        tracing::info!(
            target: AUDIT_TARGET,
            account = %format_args!("{:032x}", account.0),
            op = "delete",
            at_s = now_s,
        );
        Ok(Response::new(wire::DeleteAccountResponse {}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearer_reads_only_64_lowercase_hex() {
        let hex = "00".repeat(31) + "ff";
        assert_eq!(
            bearer(format!("Bearer {hex}").as_bytes()).map(|t| t[31]),
            Some(0xff)
        );
        for bad in [
            format!("Bearer {}", hex.to_uppercase()),
            format!("bearer {hex}"),
            format!("Bearer {}", &hex[1..]),
            format!("Bearer {hex}0"),
            format!("Bearer  {hex}"),
            String::new(),
        ] {
            assert!(bearer(bad.as_bytes()).is_none(), "{bad}");
        }
    }
}
