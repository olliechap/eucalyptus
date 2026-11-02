//! The `Accounts` service: the generated trait over an [`AccountStore`], the interceptor that
//! authenticates calls, and the mapping from store errors to gRPC statuses. A status message
//! never holds a token, key, name, platform account or telemetry id.

use std::sync::Arc;

use euc_online::{wire, AccountId};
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

fn store_status(err: StoreError) -> Status {
    match err {
        StoreError::Unauthenticated => Status::unauthenticated(NOT_AUTHENTICATED),
        StoreError::StaleRevision => Status::aborted("stale revision; read and write again"),
        StoreError::TooLarge => Status::resource_exhausted("profile bytes over the cap"),
        StoreError::Internal => Status::internal("internal error"),
    }
}

/// Authenticates every call that carries `authorization: Bearer <64 lowercase hex>`, puts the
/// [`Caller`] in its extensions, and removes the header, so no handler and no `Debug` of the
/// request can print it. A call without the header goes on unauthenticated: only `Login`
/// accepts that, and every other handler answers `Unauthenticated`. Shared by every service
/// over the one store (ONLN-03 reuses it).
#[derive(Clone)]
pub struct AuthInterceptor {
    store: Arc<dyn AccountStore>,
    clock: Arc<dyn Clock>,
}

impl AuthInterceptor {
    pub fn new(store: Arc<dyn AccountStore>, clock: Arc<dyn Clock>) -> Self {
        Self { store, clock }
    }
}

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

impl tonic::service::Interceptor for AuthInterceptor {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        let Some(value) = request.metadata_mut().remove("authorization") else {
            return Ok(request);
        };
        let token =
            bearer(value.as_bytes()).ok_or_else(|| Status::unauthenticated(NOT_AUTHENTICATED))?;
        let account = self
            .store
            .authenticate(&token, self.clock.now_s())
            .map_err(store_status)?;
        request.extensions_mut().insert(Caller(account));
        Ok(request)
    }
}

fn caller<T>(request: &Request<T>) -> Result<AccountId, Status> {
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
        let export = self.store.export(account).map_err(store_status)?;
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
