//! Fleet allocation (ONLN-05): which dedicated server hosts a private session.
//!
//! [`Fleet`] has two backends. [`StaticFleet`] names one server for every session, as ONLN-04
//! did. [`AgonesFleet`] asks an Agones cluster for a `Ready` game server through the Kubernetes
//! API, and hands the server its session's join key in the allocation's annotations (ruling R1).
//! It reaches the API one of two ways:
//!
//! - **In the cluster** ([`AgonesFleet::in_cluster`], ONLN-18; reviews/onln18-plan-review.md,
//!   C11 to C15): over TLS to `KUBERNETES_SERVICE_HOST`, an IP literal checked against the
//!   certificate's IP SAN under the service-account CA only, with the projected service-account
//!   token, reread before every call, as the bearer token. The deployment mode.
//! - **Through `kubectl proxy`** (`AgonesFleet::new`, `tools` builds only; ONLN-05 ruling R2):
//!   plain HTTP to a loopback address. This path has no bearer token to send.
//!
//! The store keeps one [`Placement`] per live session. The store's lock is never held across an
//! allocation: the first join records `Allocating` under the lock, the allocation runs outside
//! it, and its result is stored under the lock again ([`Placements`], ruling R3).
//!
//! Nothing here logs, prints or returns a reply body or a session key: [`FleetError`]'s texts
//! are fixed, and [`AllocationRequest`] and [`FleetServer`] print redacted.

use std::collections::BTreeMap;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use euc_online::http1::{request_with_body, Event, ResponseReader};
use euc_online::{AccountId, ImageDigest, RegionId, SessionId, SessionJoinKey};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::{Zeroize, Zeroizing};

/// The settings key for [`FleetConfig::allocation_timeout`].
pub const ALLOCATION_TIMEOUT_KEY: &str = "online.allocation_timeout_s";
/// `online.allocation_timeout_s`'s default.
pub const DEFAULT_ALLOCATION_TIMEOUT_S: u64 = 30;

/// How long one `JoinSession` call waits for its session's allocation before it answers
/// `Unavailable`, [`STARTING`], which the SDK documents as "try again". Shorter than the SDK's
/// call deadline (`euc_online::DEFAULT_TIMEOUT`, 10 s), so the call always answers; the
/// allocation goes on without it and the retry finds the server (ruling R3.5).
pub const JOIN_WAIT: Duration = Duration::from_secs(5);

/// `Unavailable`'s text while a session's server is being allocated.
pub const STARTING: &str = "the session's server is starting; try again";
/// `Unavailable`'s text when the fleet has no server for the session.
pub const NO_SERVER: &str = "no server is free for the session; try again";
/// `ResourceExhausted`'s text when an account starts allocations too fast.
pub const TOO_MANY_ALLOCATIONS: &str = "too many allocations";

/// Allocations one account may start at once (ruling R3.3). A constant, not a setting: it
/// bounds how fast a create, join and end loop can drain a region's ready servers, a safety
/// rule, while a party that plays normally starts one allocation a session.
pub const ALLOCATION_BURST: u64 = 4;
/// The allocation bucket gains one allocation every this many seconds, up to the burst.
pub const ALLOCATION_REFILL_S: u64 = 30;
/// The most accounts with an allocation bucket; past it a full bucket is swept first.
pub const MAX_ALLOCATION_BUCKETS: usize = 65_536;

/// The largest Kubernetes API reply read.
pub const MAX_REPLY_BYTES: usize = 64 * 1024;
/// Room for an allocation's body: about 450 bytes with the longest labels, so it is written into
/// one buffer that never moves (ONLN-20). A body that would not fit is refused, in every build
/// (ONLN-29).
const MAX_ALLOCATION_BODY_BYTES: usize = 4096;
/// The longest fleet name: a Kubernetes label value's limit, since the fleet's servers carry it
/// under [`FLEET_LABEL`] (ONLN-29). With the region's [`euc_online::REGION_ID_MAX`], it bounds
/// the allocation body well inside its buffer.
pub const MAX_FLEET_NAME_BYTES: usize = 63;
/// Where the services' projected service-account volume is mounted (C13): the token and the
/// cluster CA, `ca.crt`, from the `kube-root-ca.crt` ConfigMap.
pub const SERVICE_ACCOUNT_DIR: &str = "/var/run/secrets/kubernetes.io/serviceaccount";
/// The largest service-account token read (C12).
pub const MAX_TOKEN_BYTES: u64 = 16 * 1024;
/// The largest cluster CA bundle read.
pub const MAX_CA_BYTES: u64 = 256 * 1024;
/// How long [`AgonesFleet`] waits before it asks again after Agones answers `Contention`.
pub const CONTENTION_RETRY: Duration = Duration::from_millis(100);

/// The annotation that names the session, as 32 lowercase hex characters.
pub const SESSION_ANNOTATION: &str = "eucalyptus.dev/session";
/// The annotation that carries the join key's id, as a decimal `u8`.
pub const JOIN_KEY_ID_ANNOTATION: &str = "eucalyptus.dev/join-key-id";
/// The annotation that carries the session's join key, as 64 lowercase hex characters.
pub const JOIN_KEY_ANNOTATION: &str = "eucalyptus.dev/join-key";
/// The label every game server of a region carries, with the region id.
pub const REGION_LABEL: &str = "eucalyptus.dev/region";
/// The label every game server of the fleet carries, with `--fleet-name`. One Agones `Fleet`
/// per region carries it, so the selector picks the region by [`REGION_LABEL`].
pub const FLEET_LABEL: &str = "eucalyptus.dev/fleet";

/// The fleet settings the services read at start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FleetConfig {
    /// `online.allocation_timeout_s`: bounds one allocation, contention retries included.
    pub allocation_timeout: Duration,
    /// How long a join waits for its session's allocation: [`JOIN_WAIT`], a constant tied to
    /// the SDK's deadline; tests shorten it.
    pub join_wait: Duration,
}

impl Default for FleetConfig {
    fn default() -> Self {
        Self {
            allocation_timeout: Duration::from_secs(DEFAULT_ALLOCATION_TIMEOUT_S),
            join_wait: JOIN_WAIT,
        }
    }
}

impl FleetConfig {
    /// The settings from the game's saved `online.*` values; out of range (5 to 120) keeps the
    /// default.
    pub fn from_settings(get: impl Fn(&str) -> Option<i64>) -> Self {
        Self {
            allocation_timeout: get(ALLOCATION_TIMEOUT_KEY)
                .filter(|v| (5..=120).contains(v))
                .map_or(Self::default().allocation_timeout, |v| {
                    Duration::from_secs(v as u64)
                }),
            ..Self::default()
        }
    }
}

/// A server the fleet allocated to one session.
#[derive(Clone, PartialEq, Eq)]
pub struct FleetServer {
    /// The game server's name in the fleet, used to release it.
    pub name: String,
    /// Where clients connect.
    pub endpoint: SocketAddr,
    /// The server image, by digest.
    pub image: ImageDigest,
    /// The https URL of the server's WebTransport gateway sidecar, when it has one (ONLN-31,
    /// TRAN-43): where a browser client connects.
    pub web_gateway: Option<String>,
}

impl std::fmt::Debug for FleetServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FleetServer")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// What an allocation hands the fleet: the session, its region and the session's join key.
pub struct AllocationRequest {
    pub session: SessionId,
    pub region: RegionId,
    pub join_key: SessionJoinKey,
}

impl std::fmt::Debug for AllocationRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AllocationRequest(..)")
    }
}

/// Why an allocation or a release failed. The texts are fixed and never quote a reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FleetError {
    /// The fleet has no `Ready` server in the region.
    #[error("no ready server")]
    NoReadyServer,
    /// The allocation did not finish within `online.allocation_timeout_s`.
    #[error("the allocation timed out")]
    Timeout,
    /// The Kubernetes API could not be reached.
    #[error("the fleet API could not be reached")]
    Unreachable,
    /// The Kubernetes API answered with a status other than success.
    #[error("the fleet API refused the request")]
    Refused,
    /// The reply could not be read.
    #[error("the fleet API's reply could not be read")]
    Malformed,
    /// The base URL is not plain HTTP to a loopback address.
    #[error("the fleet API must be http:// to a loopback address")]
    NotLoopback,
    /// In the cluster: the service-account token is missing, unreadable or malformed, or the
    /// API answered 401 or 403. Never quotes the token or the reply.
    #[error("the fleet API did not accept the services' service account")]
    Unauthorized,
    /// In the cluster: `KUBERNETES_SERVICE_HOST` is not an IP literal or
    /// `KUBERNETES_SERVICE_PORT` is not a port.
    #[error("KUBERNETES_SERVICE_HOST must be an IP address and KUBERNETES_SERVICE_PORT a port")]
    NotInCluster,
    /// In the cluster: the service-account CA could not be read or holds no certificate.
    #[error("the cluster CA could not be read")]
    BadCa,
    /// In the cluster: the API server's certificate was refused under the cluster CA (an
    /// unknown issuer, or no IP SAN for the address dialled). Nothing was sent.
    #[error("the fleet API's certificate was refused")]
    Untrusted,
    /// The allocation's region is not a region id ([`euc_online::valid_region_id`]), so its
    /// body could outgrow its buffer. Refused before the join key is written (ONLN-29).
    #[error("the allocation's region is not a region id, or its body would not fit")]
    OutOfBounds,
}

/// The game-server name the start-up self-check reads (#438 addendum, D1): a valid object name
/// no fleet ever uses, so the read is answered 404 once the services may read game servers.
pub const FLEET_SELF_CHECK_NAME: &str = "euc-fleet-self-check";

/// The longest wait between two self-checks while the API is unreachable.
pub const SELF_CHECK_MAX_WAIT: Duration = Duration::from_secs(60);

/// What the fleet API's start-up check found (D1), reported on `/healthz` for information.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FleetApiStatus {
    /// Not checked yet.
    Unchecked = 0,
    /// The services' account read a game server (200 or 404).
    Ok = 1,
    /// The API could not be reached or answered 5xx; the check retries.
    Unreachable = 2,
    /// The API refused the services: a configuration fault.
    Refused = 3,
}

impl FleetApiStatus {
    /// The `/healthz` field's value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unchecked => "unchecked",
            Self::Ok => "ok",
            Self::Unreachable => "unreachable",
            Self::Refused => "refused",
        }
    }
}

/// The last [`FleetApiStatus`], shared with `/healthz`.
#[derive(Clone, Debug, Default)]
pub struct FleetApiHealth(Arc<std::sync::atomic::AtomicU8>);

impl FleetApiHealth {
    pub fn get(&self) -> FleetApiStatus {
        match self.0.load(std::sync::atomic::Ordering::Relaxed) {
            1 => FleetApiStatus::Ok,
            2 => FleetApiStatus::Unreachable,
            3 => FleetApiStatus::Refused,
            _ => FleetApiStatus::Unchecked,
        }
    }

    fn set(&self, status: FleetApiStatus) {
        self.0
            .store(status as u8, std::sync::atomic::Ordering::Relaxed);
    }
}

/// One self-check's verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelfCheck {
    /// 200 or 404, kept for the log: authenticated and authorized.
    Ready(u16),
    /// A configuration fault that a retry cannot fix: stop the service.
    Fault(FleetError),
    /// Unreachable, a timeout or a 5xx (or 429): retry.
    Transient,
}

/// Reads one answer of the self-check.
fn verdict(answer: Result<u16, FleetError>) -> SelfCheck {
    match answer {
        Ok(status @ (200 | 404)) => SelfCheck::Ready(status),
        Ok(429 | 500..=599) => SelfCheck::Transient,
        Ok(_) => SelfCheck::Fault(FleetError::Refused),
        Err(FleetError::Unreachable | FleetError::Timeout | FleetError::Malformed) => {
            SelfCheck::Transient
        }
        Err(err) => SelfCheck::Fault(err),
    }
}

/// Where sessions run.
#[tonic::async_trait]
pub trait Fleet: Send + Sync + 'static {
    /// A server for `request`'s session, which now holds its join key.
    async fn allocate(&self, request: &AllocationRequest) -> Result<FleetServer, FleetError>;
    /// Gives `server` back; it is never handed to another session.
    async fn release(&self, server: &FleetServer) -> Result<(), FleetError>;
    /// Whether every session shares one server, which is then never released.
    fn is_static(&self) -> bool {
        false
    }
}

/// One server for every session (ONLN-04's behaviour): `--session-server`.
pub struct StaticFleet {
    server: SocketAddr,
    web_gateways: BTreeMap<RegionId, String>,
}

impl StaticFleet {
    pub fn new(server: SocketAddr) -> Self {
        Self {
            server,
            web_gateways: BTreeMap::new(),
        }
    }

    /// The server's WebTransport gateway URL as each region's sessions see it
    /// (`--session-gateway region=url`, ONLN-31); a region not named has none.
    pub fn with_web_gateways(mut self, gateways: BTreeMap<RegionId, String>) -> Self {
        self.web_gateways = gateways;
        self
    }
}

#[tonic::async_trait]
impl Fleet for StaticFleet {
    async fn allocate(&self, request: &AllocationRequest) -> Result<FleetServer, FleetError> {
        Ok(FleetServer {
            name: "static".into(),
            endpoint: self.server,
            image: ImageDigest([0; 32]),
            web_gateway: self.web_gateways.get(&request.region).cloned(),
        })
    }

    async fn release(&self, _server: &FleetServer) -> Result<(), FleetError> {
        Ok(())
    }

    fn is_static(&self) -> bool {
        true
    }
}

/// Where one session's server stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placement {
    /// An allocation is running outside the lock; `ticket` names it.
    Allocating { ticket: u64 },
    /// The session's server.
    Allocated(FleetServer),
}

/// The sessions' placements, the servers to release, and the per-account allocation buckets,
/// held under the store's lock beside the sessions.
#[derive(Debug, Default)]
pub struct Placements {
    by_session: BTreeMap<SessionId, Placement>,
    to_release: Vec<FleetServer>,
    /// Per account: (units, last refill in seconds); a full bucket holds
    /// `ALLOCATION_BURST * ALLOCATION_REFILL_S` units and an allocation costs `ALLOCATION_REFILL_S`.
    buckets: BTreeMap<AccountId, (u64, u64)>,
    next_ticket: u64,
    /// The fleet is static: its one server is never released and its mint bucket is shared.
    pub shared_server: bool,
}

impl Placements {
    pub fn get(&self, session: SessionId) -> Option<&Placement> {
        self.by_session.get(&session)
    }

    /// Charges one allocation to `account` (ruling R3.3); `false` when its bucket is empty.
    pub fn charge(&mut self, account: AccountId, now_s: u64) -> bool {
        let full = ALLOCATION_BURST * ALLOCATION_REFILL_S;
        if !self.buckets.contains_key(&account) && self.buckets.len() >= MAX_ALLOCATION_BUCKETS {
            self.sweep(now_s);
            if self.buckets.len() >= MAX_ALLOCATION_BUCKETS {
                return false;
            }
        }
        let (units, last) = self.buckets.entry(account).or_insert((full, now_s));
        *units = (*units + now_s.saturating_sub(*last)).min(full);
        *last = now_s.max(*last);
        if *units < ALLOCATION_REFILL_S {
            return false;
        }
        *units -= ALLOCATION_REFILL_S;
        true
    }

    /// Records that `session`'s allocation started, and returns its ticket.
    pub fn start(&mut self, session: SessionId) -> u64 {
        self.next_ticket += 1;
        let ticket = self.next_ticket;
        self.by_session
            .insert(session, Placement::Allocating { ticket });
        ticket
    }

    /// Stores what allocation `ticket` for `session` gave. `live`: whether the session is still
    /// live. Returns a server to release now: one allocated for a session that ended, or whose
    /// placement another allocation replaced. A failure clears the placement, so the next join
    /// allocates again.
    pub fn finish(
        &mut self,
        session: SessionId,
        ticket: u64,
        server: Option<FleetServer>,
        live: bool,
    ) -> Option<FleetServer> {
        let current = matches!(
            self.by_session.get(&session),
            Some(Placement::Allocating { ticket: t }) if *t == ticket
        );
        match server {
            Some(server) if current && live => {
                self.by_session
                    .insert(session, Placement::Allocated(server));
                None
            }
            Some(server) => {
                if current {
                    self.by_session.remove(&session);
                }
                (!self.shared_server).then_some(server)
            }
            None => {
                if current {
                    self.by_session.remove(&session);
                }
                None
            }
        }
    }

    /// Ends the placements of `ended` sessions. Each allocated server is queued for release once,
    /// and returned so its mint bucket can be dropped, unless the fleet is static or another
    /// session holds the same address.
    pub fn end(&mut self, ended: &[SessionId]) -> Vec<SocketAddr> {
        let mut freed = Vec::new();
        for id in ended {
            if let Some(Placement::Allocated(server)) = self.by_session.remove(id) {
                if self.shared_server {
                    continue;
                }
                let shared = self
                    .by_session
                    .values()
                    .any(|p| matches!(p, Placement::Allocated(s) if s.endpoint == server.endpoint));
                if !shared {
                    freed.push(server.endpoint);
                }
                self.to_release.push(server);
            }
        }
        freed
    }

    /// Queues `server` for release.
    pub fn release_later(&mut self, server: FleetServer) {
        self.to_release.push(server);
    }

    /// The servers to release, each once.
    pub fn take_released(&mut self) -> Vec<FleetServer> {
        std::mem::take(&mut self.to_release)
    }

    /// Drops every full allocation bucket.
    pub fn sweep(&mut self, now_s: u64) {
        let full = ALLOCATION_BURST * ALLOCATION_REFILL_S;
        self.buckets
            .retain(|_, (units, last)| *units + now_s.saturating_sub(*last) < full);
    }

    /// Placements held, for tests.
    pub fn len(&self) -> usize {
        self.by_session.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_session.is_empty()
    }
}

/// Releases `server` through `fleet`, retrying a failure with a growing wait; logs only the
/// server's name. A server that is never released shuts itself down (ruling R3.4).
pub async fn release_with_retry(fleet: Arc<dyn Fleet>, server: FleetServer) {
    let mut wait = Duration::from_millis(500);
    for attempt in 1..=5 {
        match fleet.release(&server).await {
            Ok(()) => return,
            Err(err) => {
                tracing::warn!(server = %server.name, attempt, %err, "a fleet release failed");
                tokio::time::sleep(wait).await;
                wait *= 2;
            }
        }
    }
}

/// An Agones fleet, through the Kubernetes API in the cluster or, in `tools` builds, through
/// `kubectl proxy` on loopback.
///
/// The service-account token is sent only by [`Fleet::allocate`], [`Fleet::release`] and
/// [`AgonesFleet::self_check`]: the general call path is private (#439 review F5).
///
/// ```compile_fail,E0624
/// let _ = euc_online_svc::fleet::AgonesFleet::call;
/// ```
pub struct AgonesFleet {
    api: Api,
    namespace: String,
    fleet: String,
    image: ImageDigest,
    timeout: Duration,
    /// The gateway sidecar's path, from [`WEB_GATEWAY_PATH_KEY`].
    gateway_path: String,
}

impl std::fmt::Debug for AgonesFleet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (mode, addr) = match &self.api {
            #[cfg(feature = "tools")]
            Api::Proxy { addr, .. } => ("kubectl proxy", addr),
            Api::InCluster(api) => ("in cluster", &api.addr),
        };
        f.debug_struct("AgonesFleet")
            .field("mode", &mode)
            .field("api", addr)
            .field("namespace", &self.namespace)
            .field("fleet", &self.fleet)
            .finish_non_exhaustive()
    }
}

/// How the fleet reaches the Kubernetes API.
enum Api {
    /// Plain HTTP to `kubectl proxy` on loopback, which signs in for the services. No token.
    #[cfg(feature = "tools")]
    Proxy { addr: SocketAddr, host: String },
    /// TLS to the API server with the service account's token (C11, C12).
    InCluster(InClusterApi),
}

/// The files of the services' projected service-account volume (C13).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceAccountFiles {
    /// The projected token, which kubelet rotates; read before every call.
    pub token: PathBuf,
    /// The cluster CA bundle, PEM; read at start and again after a failed verification.
    pub ca: PathBuf,
}

impl Default for ServiceAccountFiles {
    fn default() -> Self {
        let dir = Path::new(SERVICE_ACCOUNT_DIR);
        Self {
            token: dir.join("token"),
            ca: dir.join("ca.crt"),
        }
    }
}

/// The API server's address from `KUBERNETES_SERVICE_HOST` and `KUBERNETES_SERVICE_PORT`
/// (C11): an IP literal, IPv4 or IPv6 with no zone, and a port other than 0. A name is refused,
/// and nothing is looked up.
pub fn in_cluster_address(
    host: Option<&str>,
    port: Option<&str>,
) -> Result<SocketAddr, FleetError> {
    let ip: IpAddr = host
        .and_then(|h| h.parse().ok())
        .ok_or(FleetError::NotInCluster)?;
    let port = port
        .and_then(|p| p.parse::<u16>().ok())
        .filter(|p| *p != 0)
        .ok_or(FleetError::NotInCluster)?;
    Ok(SocketAddr::new(ip, port))
}

/// Reads at most `max` bytes of `path`; more is an error. The buffer is sized for the most it
/// reads, so it never moves and leaves no copy of a token behind (ONLN-20); it is wiped when
/// dropped, and a caller that keeps it wipes it itself.
fn read_capped(path: &Path, max: u64) -> Option<Zeroizing<Vec<u8>>> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(max as usize + 1));
    file.take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

/// The `Authorization` header's value, built only here, on the in-cluster path (C12). Never
/// printed.
struct Bearer(String);

/// The header is wiped once the request is written (ONLN-20).
impl Drop for Bearer {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for Bearer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Bearer(..)")
    }
}

impl Bearer {
    /// The token in `path`: at most 16 KiB, one trailing newline trimmed, then non-empty
    /// visible ASCII with no whitespace. Anything else is [`FleetError::Unauthorized`].
    fn read(path: &Path) -> Result<Self, FleetError> {
        let bytes = read_capped(path, MAX_TOKEN_BYTES).ok_or(FleetError::Unauthorized)?;
        let token = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
        if token.is_empty() || !token.iter().all(|b| b.is_ascii_graphic()) {
            return Err(FleetError::Unauthorized);
        }
        let token = std::str::from_utf8(token).map_err(|_| FleetError::Unauthorized)?;
        // One allocation of exactly its length, so no copy is left in a buffer that grew.
        let mut header = String::with_capacity("Bearer ".len() + token.len());
        header.push_str("Bearer ");
        header.push_str(token);
        Ok(Self(header))
    }
}

/// The API server in the cluster: its address, checked against the certificate's IP SAN
/// under the service-account CA.
struct InClusterApi {
    addr: SocketAddr,
    /// The address as the TLS server name, so the IP SAN is checked (C11).
    server_name: String,
    /// The `Host` header: the address, an IPv6 one bracketed.
    host: String,
    files: ServiceAccountFiles,
    client: RwLock<euc_tls::AsyncTlsClient>,
}

impl InClusterApi {
    fn new(addr: SocketAddr, files: ServiceAccountFiles) -> Result<Self, FleetError> {
        let client = Self::client(&files.ca)?;
        Ok(Self {
            addr,
            server_name: addr.ip().to_string(),
            host: addr.to_string(),
            files,
            client: RwLock::new(client),
        })
    }

    /// A TLS client that trusts only the CA in `ca` and speaks HTTP/1.1.
    fn client(ca: &Path) -> Result<euc_tls::AsyncTlsClient, FleetError> {
        let pem = read_capped(ca, MAX_CA_BYTES).ok_or(FleetError::BadCa)?;
        euc_tls::AsyncTlsClient::new(&pem, &[b"http/1.1"]).map_err(|_| FleetError::BadCa)
    }

    fn current(&self) -> euc_tls::AsyncTlsClient {
        match self.client.read() {
            Ok(client) => client.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Rereads the CA after a failed verification, so a rotated `kube-root-ca.crt` is picked
    /// up by the next call (C12). A CA that does not read keeps the old one.
    fn reload_ca(&self) {
        let Ok(client) = Self::client(&self.files.ca) else {
            tracing::warn!("the cluster CA could not be reread; the old one is kept");
            return;
        };
        match self.client.write() {
            Ok(mut slot) => *slot = client,
            Err(poisoned) => *poisoned.into_inner() = client,
        }
    }
}

/// Whether `name` is a Kubernetes object name (RFC 1123 subdomain): it goes into a path.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
        && !name.starts_with(['-', '.'])
        && !name.ends_with(['-', '.'])
}

/// The address of `http://<loopback>[:port]` with no path, or why not. `localhost` is
/// `127.0.0.1`, with no lookup. No flag or variable loosens this (ruling R2.1).
pub fn loopback_base(url: &str) -> Result<SocketAddr, FleetError> {
    let rest = url.strip_prefix("http://").ok_or(FleetError::NotLoopback)?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains(['/', '@', '?', '#']) {
        return Err(FleetError::NotLoopback);
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(':') || h.starts_with('[') => {
            (h, p.parse::<u16>().map_err(|_| FleetError::NotLoopback)?)
        }
        _ => (rest, 80),
    };
    let ip: IpAddr = match host {
        "localhost" => IpAddr::V4(Ipv4Addr::LOCALHOST),
        h => h
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse()
            .map_err(|_| FleetError::NotLoopback)?,
    };
    if !crate::serve::is_loopback(ip) {
        return Err(FleetError::NotLoopback);
    }
    Ok(SocketAddr::new(ip, port))
}

/// A writer into a `Vec` that refuses a write past the `Vec`'s capacity instead of growing it,
/// so a buffer that holds a key never moves and leaves a copy behind (ONLN-29).
struct FixedBuffer<'a>(&'a mut Vec<u8>);

impl std::io::Write for FixedBuffer<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() > self.0.capacity() - self.0.len() {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl AgonesFleet {
    /// The fleet `fleet` in `namespace`, through the API at `base` (`http://` to loopback only,
    /// `kubectl proxy`), whose servers run the image `image`; each allocation is bounded by
    /// `timeout`. `tools` builds only (ruling R2).
    #[cfg(feature = "tools")]
    pub fn new(
        base: &str,
        namespace: &str,
        fleet: &str,
        image: ImageDigest,
        timeout: Duration,
    ) -> Result<Self, FleetError> {
        let addr = loopback_base(base)?;
        let api = Api::Proxy {
            addr,
            host: addr.to_string(),
        };
        Self::with_api(api, namespace, fleet, image, timeout)
    }

    /// The fleet `fleet` in `namespace` through the API server at `api` (from
    /// [`in_cluster_address`]) over TLS, trusting only the CA in `files.ca` and signing in
    /// with the token in `files.token` (C11, C12). The CA must read at start.
    pub fn in_cluster(
        api: SocketAddr,
        files: ServiceAccountFiles,
        namespace: &str,
        fleet: &str,
        image: ImageDigest,
        timeout: Duration,
    ) -> Result<Self, FleetError> {
        let api = Api::InCluster(InClusterApi::new(api, files)?);
        Self::with_api(api, namespace, fleet, image, timeout)
    }

    /// [`AgonesFleet::in_cluster`] as a pod runs it: the API from `KUBERNETES_SERVICE_HOST`
    /// and `KUBERNETES_SERVICE_PORT` ([`in_cluster_address`]) and the projected volume at
    /// [`SERVICE_ACCOUNT_DIR`]. `online-accounts` and the `fleet_probe` example both build
    /// their fleet here (D2).
    pub fn in_cluster_from_env(
        namespace: &str,
        fleet: &str,
        image: ImageDigest,
        timeout: Duration,
    ) -> Result<Self, FleetError> {
        let var = |name: &str| std::env::var(name).ok();
        let api = in_cluster_address(
            var("KUBERNETES_SERVICE_HOST").as_deref(),
            var("KUBERNETES_SERVICE_PORT").as_deref(),
        )?;
        Self::in_cluster(
            api,
            ServiceAccountFiles::default(),
            namespace,
            fleet,
            image,
            timeout,
        )
    }

    fn with_api(
        api: Api,
        namespace: &str,
        fleet: &str,
        image: ImageDigest,
        timeout: Duration,
    ) -> Result<Self, FleetError> {
        // The fleet name is a label value in every allocation body, so it is bounded here
        // (ONLN-29).
        if !valid_name(namespace) || !valid_name(fleet) || fleet.len() > MAX_FLEET_NAME_BYTES {
            return Err(FleetError::Malformed);
        }
        Ok(Self {
            api,
            namespace: namespace.into(),
            fleet: fleet.into(),
            image,
            timeout,
            gateway_path: WEB_GATEWAY_PATH.into(),
        })
    }

    /// The path the game's gateways serve sessions on, from the saved `net.gateway.path`
    /// (ONLN-31): `/`, then printable ASCII, at most 256 bytes. Without it, the default.
    pub fn with_gateway_path(mut self, path: &str) -> Result<Self, FleetError> {
        if !path.starts_with('/')
            || path.len() > WEB_GATEWAY_PATH_MAX
            || !path.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(FleetError::Malformed);
        }
        self.gateway_path = path.into();
        Ok(self)
    }

    /// The allocation's JSON: a `Ready` server of this fleet in the region, never an
    /// `Allocated` one (ruling R1.4), with the three annotations.
    ///
    /// The body holds the session's join key: it is written into one buffer that never moves,
    /// and the hex and the JSON value it was built from are wiped (ONLN-20). The caller wipes
    /// the body once sent. The fleet name ([`MAX_FLEET_NAME_BYTES`], checked when the fleet is
    /// made) and the region (a region id, checked here before the key is written) are bounded
    /// so the body fits; a body that would still outgrow the buffer is refused and wiped, in
    /// every build, rather than moved (ONLN-29).
    pub fn allocation_body(&self, request: &AllocationRequest) -> Result<Vec<u8>, FleetError> {
        if !euc_online::valid_region_id(&request.region.0) {
            return Err(FleetError::OutOfBounds);
        }
        let mut key = request.join_key.annotation_hex();
        #[cfg(test)]
        tests::key_written();
        let mut value = serde_json::json!({
            "apiVersion": "allocation.agones.dev/v1",
            "kind": "GameServerAllocation",
            "spec": {
                "selectors": [{
                    "matchLabels": {
                        FLEET_LABEL: self.fleet,
                        REGION_LABEL: request.region.0,
                    },
                    "gameServerState": "Ready",
                }],
                "metadata": {
                    "annotations": {
                        SESSION_ANNOTATION: hex(&request.session.0.to_be_bytes()),
                        JOIN_KEY_ID_ANNOTATION: request.join_key.key_id().to_string(),
                        JOIN_KEY_ANNOTATION: key,
                    }
                }
            }
        });
        key.zeroize();
        let mut body = Vec::with_capacity(MAX_ALLOCATION_BODY_BYTES);
        let wrote = serde_json::to_writer(FixedBuffer(&mut body), &value);
        wipe_json(&mut value);
        if wrote.is_err() {
            body.zeroize();
            return Err(FleetError::OutOfBounds);
        }
        Ok(body)
    }

    /// One read of [`FLEET_SELF_CHECK_NAME`] through the same call path as allocate and
    /// release (D1).
    pub async fn self_check(&self) -> SelfCheck {
        let path = format!(
            "/apis/agones.dev/v1/namespaces/{}/gameservers/{FLEET_SELF_CHECK_NAME}",
            self.namespace
        );
        let deadline = tokio::time::Instant::now() + self.timeout;
        verdict(self.call("GET", &path, &[], deadline).await.map(|(s, _)| s))
    }

    /// One request and its reply's status and body, by `deadline`: the one path allocate,
    /// release and the self-check share (C15). Private, so the token is only ever sent on
    /// those three calls (#439 review F5).
    async fn call(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        deadline: tokio::time::Instant,
    ) -> Result<(u16, Zeroizing<Vec<u8>>), FleetError> {
        tokio::time::timeout_at(deadline, self.call_inner(method, path, body))
            .await
            .map_err(|_| FleetError::Timeout)?
    }

    async fn call_inner(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
    ) -> Result<(u16, Zeroizing<Vec<u8>>), FleetError> {
        const HEADERS: [(&str, &str); 3] = [
            ("content-type", "application/json"),
            ("accept", "application/json"),
            ("connection", "close"),
        ];
        match &self.api {
            #[cfg(feature = "tools")]
            Api::Proxy { addr, host } => {
                let tcp = tokio::net::TcpStream::connect(addr)
                    .await
                    .map_err(|_| FleetError::Unreachable)?;
                let out = Zeroizing::new(request_with_body(method, path, host, &HEADERS, body));
                exchange(tcp, &out).await
            }
            Api::InCluster(api) => {
                // Reread before every call: kubelet rotates the projected token (C12).
                let bearer = Bearer::read(&api.files.token)?;
                let tcp = tokio::net::TcpStream::connect(api.addr)
                    .await
                    .map_err(|_| FleetError::Unreachable)?;
                let tls = match api.current().connect(&api.server_name, tcp).await {
                    Ok(tls) => tls,
                    Err(euc_tls::TlsError::Handshake(_)) => {
                        tracing::warn!("the fleet API's certificate was refused");
                        api.reload_ca();
                        return Err(FleetError::Untrusted);
                    }
                    Err(_) => return Err(FleetError::Unreachable),
                };
                let mut headers = HEADERS.to_vec();
                headers.push(("authorization", bearer.0.as_str()));
                // The request holds the token and, on an allocation, the session's key: one
                // buffer of exactly its length, wiped once sent (ONLN-20).
                let out =
                    Zeroizing::new(request_with_body(method, path, &api.host, &headers, body));
                drop(headers);
                drop(bearer);
                let (status, reply) = exchange(tls, &out).await?;
                if matches!(status, 401 | 403) {
                    return Err(FleetError::Unauthorized);
                }
                Ok((status, reply))
            }
        }
    }
}

/// Writes `request` to `stream` and reads one HTTP/1.1 reply: its status and body.
///
/// A reply can echo the session's key (an allocation's annotations), so it is read as a secret
/// (ONLN-20): the reader wipes what it held, the reply is sized for the largest one so it never
/// moves and is wiped when dropped, each body taken is wiped once copied, and so is the read
/// buffer.
async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    request: &[u8],
) -> Result<(u16, Zeroizing<Vec<u8>>), FleetError> {
    stream
        .write_all(request)
        .await
        .map_err(|_| FleetError::Unreachable)?;
    let mut reader = ResponseReader::wiping(MAX_REPLY_BYTES);
    let mut status = None;
    let mut reply = Zeroizing::new(Vec::with_capacity(MAX_REPLY_BYTES));
    let mut buf = Zeroizing::new([0u8; 8192]);
    loop {
        while let Some(event) = reader.next_event().map_err(|_| FleetError::Malformed)? {
            match event {
                Event::Head(head) => status = Some(head.status),
                Event::Body(mut bytes) => {
                    reply.extend_from_slice(&bytes);
                    bytes.zeroize();
                }
                Event::End { .. } => {
                    return status.map(|s| (s, reply)).ok_or(FleetError::Malformed);
                }
            }
        }
        match stream.read(&mut buf[..]).await {
            Ok(0) => reader.close(true),
            Ok(n) => reader.push(&buf[..n]),
            Err(_) => reader.close(false),
        }
    }
}

/// What Agones answered an allocation.
#[derive(Debug, PartialEq, Eq)]
pub enum AllocationReply {
    Allocated {
        name: String,
        endpoint: SocketAddr,
        /// The gateway sidecar's URL, from the port named [`WEB_GATEWAY_PORT`] (ONLN-31).
        web_gateway: Option<String>,
    },
    UnAllocated,
    Contention,
}

/// The name of a game server's port that clients reach the server itself on. With more than one
/// port, a reply must name it (never a fallback to the first port).
pub const GAME_PORT: &str = "game";
/// The name of a game server's port that its WebTransport gateway sidecar listens on (TRAN-43);
/// a server whose ports name none has no gateway (ONLN-31).
pub const WEB_GATEWAY_PORT: &str = "gateway";
/// The setting that names the path the gateway sidecar serves sessions on (its `--path`).
pub const WEB_GATEWAY_PATH_KEY: &str = "net.gateway.path";
/// [`WEB_GATEWAY_PATH_KEY`]'s default, held equal to its declaration by a test.
pub const WEB_GATEWAY_PATH: &str = "/play";
/// The longest gateway path the services put in a URL.
const WEB_GATEWAY_PATH_MAX: usize = 256;

/// Reads a `GameServerAllocation` reply: only `status.state`, `status.gameServerName`,
/// `status.address` (an IP literal) and two ports of `status.ports`, by name: [`GAME_PORT`], or
/// the only port when there is one, and [`WEB_GATEWAY_PORT`], if any, which gives the gateway's
/// URL (the fleet's record of the gateway sidecar, ONLN-31). An unknown state is not
/// allocated (ruling R3.6). Never panics.
///
/// The reply's strings, the key's annotation among them, are wiped once read (ONLN-20).
pub fn read_allocation(body: &[u8], gateway_path: &str) -> Result<AllocationReply, FleetError> {
    let mut value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| FleetError::Malformed)?;
    let read = allocation_reply(&value, gateway_path);
    wipe_json(&mut value);
    read
}

/// Wipes every string a JSON value holds (ONLN-20). Object keys are names, never secrets.
fn wipe_json(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => text.zeroize(),
        serde_json::Value::Array(items) => items.iter_mut().for_each(wipe_json),
        serde_json::Value::Object(map) => map.values_mut().for_each(wipe_json),
        _ => {}
    }
}

fn allocation_reply(
    value: &serde_json::Value,
    gateway_path: &str,
) -> Result<AllocationReply, FleetError> {
    let status = value.get("status").ok_or(FleetError::Malformed)?;
    match status.get("state").and_then(|s| s.as_str()) {
        Some("Allocated") => {}
        Some("Contention") => return Ok(AllocationReply::Contention),
        _ => return Ok(AllocationReply::UnAllocated),
    }
    let name = status
        .get("gameServerName")
        .and_then(|n| n.as_str())
        .filter(|n| valid_name(n))
        .ok_or(FleetError::Malformed)?;
    let ip: IpAddr = status
        .get("address")
        .and_then(|a| a.as_str())
        .and_then(|a| a.parse().ok())
        .ok_or(FleetError::Malformed)?;
    let ports = status
        .get("ports")
        .and_then(|p| p.as_array())
        .ok_or(FleetError::Malformed)?;
    let port_of = |p: &serde_json::Value| {
        p.get("port")
            .and_then(|p| p.as_u64())
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p != 0)
    };
    let named = |name: &str| {
        ports
            .iter()
            .find(|p| p.get("name").and_then(|n| n.as_str()) == Some(name))
    };
    let game = match (named(GAME_PORT), ports.as_slice()) {
        (Some(game), _) => game,
        // One port is the game's, unless it is the gateway's; with more, the game's must be
        // named.
        (None, [only]) if only.get("name").and_then(|n| n.as_str()) != Some(WEB_GATEWAY_PORT) => {
            only
        }
        _ => return Err(FleetError::Malformed),
    };
    let port = port_of(game).ok_or(FleetError::Malformed)?;
    let web_gateway = match named(WEB_GATEWAY_PORT) {
        Some(web) => {
            let web = port_of(web).ok_or(FleetError::Malformed)?;
            Some(format!(
                "https://{}{gateway_path}",
                SocketAddr::new(ip, web)
            ))
        }
        None => None,
    };
    Ok(AllocationReply::Allocated {
        name: name.into(),
        endpoint: SocketAddr::new(ip, port),
        web_gateway,
    })
}

#[tonic::async_trait]
impl Fleet for AgonesFleet {
    async fn allocate(&self, request: &AllocationRequest) -> Result<FleetServer, FleetError> {
        let deadline = tokio::time::Instant::now() + self.timeout;
        let path = format!(
            "/apis/allocation.agones.dev/v1/namespaces/{}/gameserverallocations",
            self.namespace
        );
        let body = Zeroizing::new(self.allocation_body(request)?);
        loop {
            let (status, reply) = self.call("POST", &path, &body, deadline).await?;
            if !(200..300).contains(&status) {
                return Err(FleetError::Refused);
            }
            match read_allocation(&reply, &self.gateway_path)? {
                AllocationReply::Allocated {
                    name,
                    endpoint,
                    web_gateway,
                } => {
                    return Ok(FleetServer {
                        name,
                        endpoint,
                        image: self.image,
                        web_gateway,
                    })
                }
                AllocationReply::UnAllocated => return Err(FleetError::NoReadyServer),
                AllocationReply::Contention => {
                    if tokio::time::Instant::now() + CONTENTION_RETRY >= deadline {
                        return Err(FleetError::Timeout);
                    }
                    tokio::time::sleep(CONTENTION_RETRY).await;
                }
            }
        }
    }

    async fn release(&self, server: &FleetServer) -> Result<(), FleetError> {
        if !valid_name(&server.name) {
            return Err(FleetError::Malformed);
        }
        let path = format!(
            "/apis/agones.dev/v1/namespaces/{}/gameservers/{}",
            self.namespace, server.name
        );
        let deadline = tokio::time::Instant::now() + self.timeout;
        match self.call("DELETE", &path, &[], deadline).await?.0 {
            // Gone already is released.
            200..=299 | 404 => Ok(()),
            _ => Err(FleetError::Refused),
        }
    }
}

/// The services' start-up check of the fleet API (D1). A fault is returned, and the service
/// stops with its fixed message; ready returns at once; a transient answer returns too, and a
/// task retries with a growing wait up to [`SELF_CHECK_MAX_WAIT`] until the API answers.
/// `health` holds the last result for `/healthz`. Each outcome is one fixed line given to
/// `report` (the binary writes it to stderr); while the API stays unreachable, at most one line
/// a minute.
pub async fn check_fleet_api(
    fleet: Arc<AgonesFleet>,
    health: FleetApiHealth,
    first_wait: Duration,
    report: impl Fn(&str) + Send + Sync + 'static,
) -> Result<(), FleetError> {
    match fleet.self_check().await {
        SelfCheck::Ready(status) => {
            health.set(FleetApiStatus::Ok);
            report(&format!("fleet API self-check: ready (HTTP {status})"));
            Ok(())
        }
        SelfCheck::Fault(err) => {
            health.set(FleetApiStatus::Refused);
            Err(err)
        }
        SelfCheck::Transient => {
            health.set(FleetApiStatus::Unreachable);
            report("fleet API self-check: the API is unreachable; retrying");
            tokio::spawn(async move {
                let mut wait = first_wait;
                let mut reported = tokio::time::Instant::now();
                loop {
                    tokio::time::sleep(wait).await;
                    match fleet.self_check().await {
                        SelfCheck::Ready(status) => {
                            health.set(FleetApiStatus::Ok);
                            report(&format!("fleet API self-check: ready (HTTP {status})"));
                            return;
                        }
                        SelfCheck::Fault(err) => {
                            health.set(FleetApiStatus::Refused);
                            report(&format!("fleet API self-check: refused: {err}"));
                            return;
                        }
                        SelfCheck::Transient => {
                            if reported.elapsed() >= Duration::from_secs(60) {
                                reported = tokio::time::Instant::now();
                                report("fleet API self-check: still unreachable; retrying");
                            }
                        }
                    }
                    wait = (wait * 2).min(SELF_CHECK_MAX_WAIT);
                }
            });
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        static KEYS_WRITTEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Called by `allocation_body` as soon as it has written the join key's hex (ONLN-29).
    pub(super) fn key_written() {
        KEYS_WRITTEN.with(|k| k.set(k.get() + 1));
    }

    fn keys_written() -> usize {
        KEYS_WRITTEN.with(|k| k.replace(0))
    }

    /// An in-cluster fleet named `fleet`, which is never dialled: a test CA, and an obviously
    /// fake key and image.
    fn fleet_named(fleet: &str) -> Result<AgonesFleet, FleetError> {
        let ca = euc_tls::LocalCa::new("euc test cluster CA").unwrap();
        let dir =
            std::env::temp_dir().join(format!("euc_bound_{}_{}", std::process::id(), fleet.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = ServiceAccountFiles {
            token: dir.join("token"),
            ca: dir.join("ca.crt"),
        };
        std::fs::write(&files.ca, &ca.cert_pem).unwrap();
        let api =
            Api::InCluster(InClusterApi::new("10.96.0.1:443".parse().unwrap(), files).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        AgonesFleet::with_api(
            api,
            "euc",
            fleet,
            ImageDigest([9; 32]),
            Duration::from_secs(1),
        )
    }

    fn request_in(region: &str) -> AllocationRequest {
        let session = SessionId(0x0123_4567);
        AllocationRequest {
            session,
            region: RegionId(region.into()),
            join_key: SessionJoinKey::from_bytes(7, session, [0x5a; 32]),
        }
    }

    /// ONLN-29: a fleet name and a region at their bounds make a body that fits its buffer
    /// without moving it; one past either bound is refused, the region before the key is
    /// written.
    #[test]
    fn the_allocation_body_cannot_outgrow_its_buffer() {
        let longest_fleet = "f".repeat(MAX_FLEET_NAME_BYTES);
        let longest_region = "r".repeat(euc_online::REGION_ID_MAX);
        let fleet = fleet_named(&longest_fleet).unwrap();
        keys_written();
        let body = fleet.allocation_body(&request_in(&longest_region)).unwrap();
        assert_eq!(keys_written(), 1);
        assert_eq!(
            body.capacity(),
            MAX_ALLOCATION_BODY_BYTES,
            "the body never moved"
        );
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains(&longest_fleet) && text.contains(&longest_region));
        // The bounds leave the body well inside its buffer.
        assert!(body.len() < MAX_ALLOCATION_BODY_BYTES / 4, "{}", body.len());

        // One past the fleet bound: no fleet, so no body and no key.
        let err = fleet_named(&"f".repeat(MAX_FLEET_NAME_BYTES + 1)).err();
        assert_eq!(err, Some(FleetError::Malformed));

        // One past the region bound, and a region that is not a region id: refused before the
        // key is written.
        for region in [
            "r".repeat(euc_online::REGION_ID_MAX + 1),
            "r".repeat(MAX_ALLOCATION_BODY_BYTES),
            "\"quoted\"".to_string(),
            String::new(),
        ] {
            let got = fleet.allocation_body(&request_in(&region));
            assert_eq!(got, Err(FleetError::OutOfBounds), "{}", region.len());
            assert_eq!(
                keys_written(),
                0,
                "the key was written for {}",
                region.len()
            );
        }
    }

    /// ONLN-29: the writer under the body refuses a write past its capacity, in every build,
    /// instead of growing the buffer.
    #[test]
    fn the_fixed_buffer_refuses_to_grow() {
        use std::io::Write;
        let mut buf = Vec::with_capacity(8);
        let start = buf.as_ptr();
        let mut w = FixedBuffer(&mut buf);
        assert_eq!(w.write(b"12345").unwrap(), 5);
        assert!(w.write(b"6789").is_err());
        assert_eq!(w.write(b"678").unwrap(), 3);
        assert!(w.write(b"9").is_err());
        assert_eq!((buf.as_slice(), buf.capacity()), (&b"12345678"[..], 8));
        assert_eq!(buf.as_ptr(), start, "the buffer never moved");
    }

    /// C11: an IPv6 API address is dialled by its bare literal, checked against the IP SAN under
    /// that name, and bracketed only in the `Host` header. (The ci host has no IPv6 loopback to
    /// dial; `euc_tls`'s IP-SAN check is the same for both families.)
    #[test]
    fn an_ipv6_api_address_is_named_bare_and_bracketed_in_host() {
        let ca = euc_tls::LocalCa::new("euc test cluster CA").unwrap();
        let dir = std::env::temp_dir().join(format!("euc_v6_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = ServiceAccountFiles {
            token: dir.join("token"),
            ca: dir.join("ca.crt"),
        };
        std::fs::write(&files.ca, &ca.cert_pem).unwrap();
        let addr: SocketAddr = "[fd00:10:96::1]:443".parse().unwrap();
        let api = InClusterApi::new(addr, files).unwrap();
        assert_eq!(api.server_name, "fd00:10:96::1");
        assert_eq!(api.host, "[fd00:10:96::1]:443");
        let v4 = InClusterApi::new("10.96.0.1:443".parse().unwrap(), api.files.clone()).unwrap();
        assert_eq!(
            (v4.server_name.as_str(), v4.host.as_str()),
            ("10.96.0.1", "10.96.0.1:443")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// ONLN-20: the API call's reply, which can echo the session's key, comes back in one
    /// buffer sized for the largest reply, read in small pieces, so it never moved; the request
    /// with the bearer header is one buffer of exactly its length; and the header is built
    /// without a buffer that grew.
    #[test]
    fn the_api_call_s_buffers_never_move() {
        let key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let body = format!(
            r#"{{"metadata":{{"annotations":{{"k":"{key}"}}}},"pad":"{}"}}"#,
            "p".repeat(9000)
        );
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (status, got) = rt.block_on(async {
            let (client, mut server) = tokio::io::duplex(512);
            let serve = async move {
                let mut head = [0u8; 64];
                let _ = server.read(&mut head).await.unwrap();
                for part in reply.as_bytes().chunks(700) {
                    server.write_all(part).await.unwrap();
                }
                drop(server);
            };
            let (out, ()) = tokio::join!(exchange(client, b"GET / HTTP/1.1\r\n\r\n"), serve);
            out.unwrap()
        });
        assert_eq!(status, 200);
        assert_eq!(got.as_slice(), body.as_bytes());
        assert_eq!(got.capacity(), MAX_REPLY_BYTES, "the reply never moved");

        let dir = std::env::temp_dir().join(format!("euc_bearer_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("token"), b"abc.def-ghi\n").unwrap();
        let bearer = Bearer::read(&dir.join("token")).unwrap();
        assert_eq!(bearer.0, "Bearer abc.def-ghi");
        assert_eq!(bearer.0.capacity(), bearer.0.len());
        let headers = [("authorization", bearer.0.as_str())];
        let request = request_with_body("POST", "/x", "h", &headers, b"{}");
        assert_eq!(request.len(), request.capacity());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// D1: how each answer of the self-check is read.
    #[test]
    fn the_self_check_reads_each_answer() {
        assert_eq!(verdict(Ok(404)), SelfCheck::Ready(404));
        assert_eq!(verdict(Ok(200)), SelfCheck::Ready(200));
        for status in [500, 503, 429] {
            assert_eq!(verdict(Ok(status)), SelfCheck::Transient, "{status}");
        }
        assert_eq!(verdict(Ok(400)), SelfCheck::Fault(FleetError::Refused));
        for err in [
            FleetError::Unreachable,
            FleetError::Timeout,
            FleetError::Malformed,
        ] {
            assert_eq!(verdict(Err(err)), SelfCheck::Transient, "{err}");
        }
        for err in [
            FleetError::Unauthorized,
            FleetError::Untrusted,
            FleetError::BadCa,
        ] {
            assert_eq!(verdict(Err(err)), SelfCheck::Fault(err), "{err}");
        }
    }

    #[test]
    fn only_loopback_http_is_a_base() {
        for ok in [
            "http://127.0.0.1:8001",
            "http://127.0.0.1:8001/",
            "http://localhost:8001",
            "http://[::1]:8001",
            "http://127.9.9.9",
        ] {
            assert!(loopback_base(ok).is_ok(), "{ok}");
        }
        for no in [
            "https://127.0.0.1:8001",
            "http://10.0.0.1:8001",
            "http://0.0.0.0:8001",
            "http://kubernetes.default:443",
            "http://user@127.0.0.1:8001",
            "http://127.0.0.1:8001/api",
            "http://127.0.0.1:99999",
            "127.0.0.1:8001",
            "",
        ] {
            assert_eq!(loopback_base(no), Err(FleetError::NotLoopback), "{no}");
        }
    }

    #[test]
    fn names_are_object_names() {
        assert!(valid_name("euc-fleet-abc12"));
        for no in ["", "A", "a/b", "a b", "-a", "a.", "a?b", &"a".repeat(254)] {
            assert!(!valid_name(no), "{no}");
        }
    }

    #[test]
    fn the_gateway_path_is_a_setting_with_the_same_default() {
        let rows = include_str!(
            "../../../../../docs/game-engine/modules/networking/transport.settings.ron"
        );
        let at = rows
            .find(&format!("key: \"{WEB_GATEWAY_PATH_KEY}\""))
            .expect("net.gateway.path is declared");
        let block = &rows[at..];
        let block = &block[..block[1..].find("key: ").map_or(block.len(), |n| n + 1)];
        assert!(
            block.contains(&format!("default: \"{WEB_GATEWAY_PATH}\"")),
            "{block}"
        );
        let body = r#"{"status":{"state":"Allocated","gameServerName":"gs","address":"10.0.0.1","ports":[{"name":"game","port":7},{"name":"gateway","port":8}]}}"#;
        match read_allocation(body.as_bytes(), "/game/join").unwrap() {
            AllocationReply::Allocated { web_gateway, .. } => {
                assert_eq!(web_gateway.as_deref(), Some("https://10.0.0.1:8/game/join"))
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_allocation_timeout_is_a_setting() {
        let rows = include_str!(
            "../../../../../docs/game-engine/modules/networking/online-services.settings.ron"
        );
        assert!(rows.contains(&format!("key: \"{ALLOCATION_TIMEOUT_KEY}\"")));
        let read = |v: i64| {
            FleetConfig::from_settings(|k| (k == ALLOCATION_TIMEOUT_KEY).then_some(v))
                .allocation_timeout
        };
        assert_eq!(read(45), Duration::from_secs(45));
        assert_eq!(read(4), Duration::from_secs(DEFAULT_ALLOCATION_TIMEOUT_S));
        assert_eq!(read(121), Duration::from_secs(DEFAULT_ALLOCATION_TIMEOUT_S));
        // A join answers inside the SDK's deadline, whatever the timeout is.
        assert!(JOIN_WAIT < euc_online::DEFAULT_TIMEOUT);
    }

    #[test]
    fn the_allocation_bucket_refills() {
        let mut p = Placements::default();
        let a = AccountId(7);
        for _ in 0..ALLOCATION_BURST {
            assert!(p.charge(a, 100));
        }
        assert!(!p.charge(a, 100));
        assert!(p.charge(AccountId(8), 100));
        assert!(!p.charge(a, 100 + ALLOCATION_REFILL_S - 1));
        assert!(p.charge(a, 100 + ALLOCATION_REFILL_S));
        p.sweep(100 + 10 * ALLOCATION_REFILL_S);
        assert!(p.buckets.is_empty());
    }
}
