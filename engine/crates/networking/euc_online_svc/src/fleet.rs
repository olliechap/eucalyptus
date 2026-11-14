//! Fleet allocation (ONLN-05): which dedicated server hosts a private session.
//!
//! [`Fleet`] has two backends. [`StaticFleet`] names one server for every session, as ONLN-04
//! did. [`AgonesFleet`] asks a local Agones cluster for a `Ready` game server through the
//! Kubernetes API (plain HTTP to a loopback `kubectl proxy`, `tools` builds only; ruling R2), and
//! hands the server its session's join key in the allocation's annotations (ruling R1).
//!
//! The store keeps one [`Placement`] per live session. The store's lock is never held across an
//! allocation: the first join records `Allocating` under the lock, the allocation runs outside
//! it, and its result is stored under the lock again ([`Placements`], ruling R3).
//!
//! Nothing here logs, prints or returns a reply body or a session key: [`FleetError`]'s texts
//! are fixed, and [`AllocationRequest`] and [`FleetServer`] print redacted.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

#[cfg(feature = "tools")]
use euc_online::http1::{request_head, Event, ResponseReader};
use euc_online::{AccountId, ImageDigest, RegionId, SessionId, SessionJoinKey};
#[cfg(feature = "tools")]
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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
}

impl StaticFleet {
    pub fn new(server: SocketAddr) -> Self {
        Self { server }
    }
}

#[tonic::async_trait]
impl Fleet for StaticFleet {
    async fn allocate(&self, _request: &AllocationRequest) -> Result<FleetServer, FleetError> {
        Ok(FleetServer {
            name: "static".into(),
            endpoint: self.server,
            image: ImageDigest([0; 32]),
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

#[cfg(feature = "tools")]
/// The Kubernetes API through `kubectl proxy` on loopback, in front of a local Agones cluster.
pub struct AgonesFleet {
    api: SocketAddr,
    host: String,
    namespace: String,
    fleet: String,
    image: ImageDigest,
    timeout: Duration,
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

#[cfg(feature = "tools")]
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(feature = "tools")]
impl AgonesFleet {
    /// The fleet `fleet` in `namespace`, through the API at `base` (`http://` to loopback only),
    /// whose servers run the image `image`; each allocation is bounded by `timeout`.
    pub fn new(
        base: &str,
        namespace: &str,
        fleet: &str,
        image: ImageDigest,
        timeout: Duration,
    ) -> Result<Self, FleetError> {
        let api = loopback_base(base)?;
        if !valid_name(namespace) || !valid_name(fleet) {
            return Err(FleetError::Malformed);
        }
        Ok(Self {
            api,
            host: api.to_string(),
            namespace: namespace.into(),
            fleet: fleet.into(),
            image,
            timeout,
        })
    }

    /// The allocation's JSON: a `Ready` server of this fleet in the region, never an
    /// `Allocated` one (ruling R1.4), with the three annotations.
    pub fn allocation_body(&self, request: &AllocationRequest) -> Vec<u8> {
        serde_json::json!({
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
                        JOIN_KEY_ANNOTATION: request.join_key.annotation_hex(),
                    }
                }
            }
        })
        .to_string()
        .into_bytes()
    }

    /// One request and its reply's status and body, by `deadline`.
    async fn call(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        deadline: tokio::time::Instant,
    ) -> Result<(u16, Vec<u8>), FleetError> {
        tokio::time::timeout_at(deadline, self.call_inner(method, path, body))
            .await
            .map_err(|_| FleetError::Timeout)?
    }

    async fn call_inner(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
    ) -> Result<(u16, Vec<u8>), FleetError> {
        let mut tcp = tokio::net::TcpStream::connect(self.api)
            .await
            .map_err(|_| FleetError::Unreachable)?;
        let mut out = request_head(
            method,
            path,
            &self.host,
            &[
                ("content-type", "application/json"),
                ("accept", "application/json"),
                ("connection", "close"),
            ],
            body.len(),
        );
        out.extend_from_slice(body);
        tcp.write_all(&out)
            .await
            .map_err(|_| FleetError::Unreachable)?;
        let mut reader = ResponseReader::new(MAX_REPLY_BYTES);
        let mut status = None;
        let mut reply = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            while let Some(event) = reader.next_event().map_err(|_| FleetError::Malformed)? {
                match event {
                    Event::Head(head) => status = Some(head.status),
                    Event::Body(bytes) => reply.extend_from_slice(&bytes),
                    Event::End { .. } => {
                        return status.map(|s| (s, reply)).ok_or(FleetError::Malformed);
                    }
                }
            }
            match tcp.read(&mut buf).await {
                Ok(0) => reader.close(true),
                Ok(n) => reader.push(&buf[..n]),
                Err(_) => reader.close(false),
            }
        }
    }
}

/// What Agones answered an allocation.
#[derive(Debug, PartialEq, Eq)]
pub enum AllocationReply {
    Allocated { name: String, endpoint: SocketAddr },
    UnAllocated,
    Contention,
}

/// Reads a `GameServerAllocation` reply: only `status.state`, `status.gameServerName`,
/// `status.address` (an IP literal) and the first port of `status.ports`. An unknown state is
/// not allocated (ruling R3.6). Never panics.
pub fn read_allocation(body: &[u8]) -> Result<AllocationReply, FleetError> {
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| FleetError::Malformed)?;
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
    let port = status
        .get("ports")
        .and_then(|p| p.as_array())
        .and_then(|p| p.first())
        .and_then(|p| p.get("port"))
        .and_then(|p| p.as_u64())
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p != 0)
        .ok_or(FleetError::Malformed)?;
    Ok(AllocationReply::Allocated {
        name: name.into(),
        endpoint: SocketAddr::new(ip, port),
    })
}

#[cfg(feature = "tools")]
#[tonic::async_trait]
impl Fleet for AgonesFleet {
    async fn allocate(&self, request: &AllocationRequest) -> Result<FleetServer, FleetError> {
        let deadline = tokio::time::Instant::now() + self.timeout;
        let path = format!(
            "/apis/allocation.agones.dev/v1/namespaces/{}/gameserverallocations",
            self.namespace
        );
        let body = self.allocation_body(request);
        loop {
            let (status, reply) = self.call("POST", &path, &body, deadline).await?;
            if !(200..300).contains(&status) {
                return Err(FleetError::Refused);
            }
            match read_allocation(&reply)? {
                AllocationReply::Allocated { name, endpoint } => {
                    return Ok(FleetServer {
                        name,
                        endpoint,
                        image: self.image,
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

#[cfg(test)]
mod tests {
    use super::*;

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
