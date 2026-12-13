//! The `Sessions` service (ONLN-04): private sessions with the party as the access list, and
//! the connect tokens that join them, over the rules in [`euc_online::session`] that the fake
//! follows too. Every call runs under the store's one lock ([`SessionStore::sessions`]), so a
//! join's membership check, both mint buckets, the mint and the `players` update are one step.
//! Status messages are the rules' fixed texts: a join the caller may not make is always
//! `NotFound` "no such session". Nothing here logs or emits telemetry, and no reply, log, audit
//! line or `Debug` holds a key: the master join key and the connect-token key stay inside the
//! store's [`euc_online::SessionHost`]. Rules: reviews/onln04-expansion-review.md.
//!
//! [`SessionStore::sessions`]: crate::store::SocialStore::sessions

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use euc_online::join::{JoinKey, JOIN_KEY_ID};
use euc_online::session::{SessionError, NO_WEB_GATEWAY};
use euc_online::social::BAD_ID;
use euc_online::{
    id128_from_wire, wire, MintConfig, MintLimits, ModeId, PlayTransport, RegionId, ResourceClass,
    ServerAllocation, SessionHost, SessionId,
};
use euc_transport::{ClientId, Key};
use tonic::{Request, Response, Status};

use crate::fleet::{
    release_with_retry, AllocationRequest, FleetConfig, Placement, Placements, NO_SERVER, STARTING,
    TOO_MANY_ALLOCATIONS,
};
use crate::service::{caller, charged, store_status, Clock};
use crate::store::SocialStore;
use crate::wire::sessions_server::Sessions;

pub use euc_online::session::{
    MINT_PER_ACCOUNT_KEY, MINT_PER_SERVER_KEY, NO_SUCH_SESSION, PRIVATE_SESSION_TICK_HZ,
};
/// Transport's connect-token lifetime, which every minted token lives (`net.token_expiry_s`,
/// 5 to 300 s, default 30).
pub const TOKEN_EXPIRY_KEY: &str = "net.token_expiry_s";

/// The connection timeout minted into private sessions' connect tokens.
pub const SESSION_TOKEN_TIMEOUT_S: u16 = 10;

/// The sessions service's configuration, read from the game's resolved settings by key
/// (`PartiesConfig`'s pattern): the two mint limits and `net.token_expiry_s`, which is every
/// connect token's lifetime. None of them is live until ONLN-05 hands deployed services the
/// game's settings; the dev binary's flags feed the reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionConfig {
    pub mint: MintConfig,
    /// `net.token_expiry_s`.
    pub token_expiry_s: u64,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            mint: MintConfig::default(),
            token_expiry_s: 30,
        }
    }
}

impl SessionConfig {
    /// Reads the keys through `get`; a missing or out-of-range value is the declared default.
    pub fn from_settings(get: impl Fn(&str) -> Option<i64>) -> Self {
        let token_expiry_s = get(TOKEN_EXPIRY_KEY)
            .and_then(|v| u64::try_from(v).ok())
            .filter(|v| (5..=300).contains(v))
            .unwrap_or(30);
        Self {
            mint: MintConfig::from_settings(&get),
            token_expiry_s,
        }
    }

    /// The startup check ([`MintConfig::check`]): the services refuse to start when one
    /// server's bucket could let more tokens live at once than half its used-token cache.
    pub fn check(&self) -> Result<(), String> {
        self.mint.check(self.token_expiry_s)
    }
}

/// The two keys private sessions mint with: transport's connect-token key and the master join
/// key. `Debug` shows neither.
#[derive(Clone, Debug)]
pub struct SessionKeys {
    pub token_key: Key,
    pub join_key: JoinKey,
    /// Dev key files the binary made or read, to print (paths only, never bytes).
    pub dev_files: Vec<PathBuf>,
}

/// Where the session keys come from.
#[derive(Clone, Debug, Default)]
pub struct KeyArgs {
    /// `--token-key-file`: 32 raw bytes, transport's server-shared connect-token key.
    pub token_key_file: Option<PathBuf>,
    /// `--join-key-file`: 32 raw bytes, the master join key.
    pub join_key_file: Option<PathBuf>,
}

/// The dev key files' names, in the per-user directory beside the dev sign-in key.
pub const DEV_TOKEN_KEY_FILE: &str = "dev-connect-token.key";
pub const DEV_JOIN_KEY_FILE: &str = "dev-join.key";

/// Reads the session keys. Key files given are read by the dev key file rules (exactly 32
/// bytes, no symlink, mode 0600). Without them, a build with `tools` that listens only on
/// loopback (`binds`) reads or creates dev key files in `dev_dir()` (the per-user config
/// directory, never the working directory or a repository); every other case refuses to start.
pub fn load_session_keys(
    args: &KeyArgs,
    binds: &[SocketAddr],
    dev_dir: impl FnOnce() -> Result<PathBuf, String>,
) -> Result<SessionKeys, String> {
    let read = |path: &Path| euc_online::join::read_key_file(path).map_err(|e| e.to_string());
    match (&args.token_key_file, &args.join_key_file) {
        (Some(token), Some(join)) => Ok(SessionKeys {
            token_key: Key(read(token)?),
            join_key: JoinKey::from_bytes(JOIN_KEY_ID, read(join)?),
            dev_files: Vec::new(),
        }),
        (Some(_), None) | (None, Some(_)) => {
            Err("--token-key-file and --join-key-file go together".into())
        }
        (None, None) => dev_session_keys(binds, dev_dir),
    }
}

#[cfg(feature = "tools")]
fn dev_session_keys(
    binds: &[SocketAddr],
    dev_dir: impl FnOnce() -> Result<PathBuf, String>,
) -> Result<SessionKeys, String> {
    if let Some(addr) = binds.iter().find(|a| !crate::is_loopback(a.ip())) {
        return Err(format!(
            "dev session keys need every address on loopback, but {addr} is not; give --token-key-file and --join-key-file"
        ));
    }
    let dir = dev_dir()?;
    let token = dir.join(DEV_TOKEN_KEY_FILE);
    let join = dir.join(DEV_JOIN_KEY_FILE);
    let read =
        |path: &Path| euc_online::join::read_or_create_key_file(path).map_err(|e| e.to_string());
    Ok(SessionKeys {
        token_key: Key(read(&token)?),
        join_key: JoinKey::from_bytes(JOIN_KEY_ID, read(&join)?),
        dev_files: vec![token, join],
    })
}

#[cfg(not(feature = "tools"))]
fn dev_session_keys(
    _binds: &[SocketAddr],
    _dev_dir: impl FnOnce() -> Result<PathBuf, String>,
) -> Result<SessionKeys, String> {
    Err("--token-key-file and --join-key-file are required: dev session keys need a build with the tools feature".into())
}

/// The per-user directory dev session keys live in: beside the dev sign-in key.
#[cfg(feature = "tools")]
pub fn default_dev_key_dir() -> Result<PathBuf, String> {
    let path = euc_online::dev::default_key_path().map_err(|e| e.to_string())?;
    path.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "no directory for dev keys".into())
}

/// What private sessions name and how they mint, from the keys and the configuration.
pub fn session_host(
    protocol_id: u64,
    keys: &SessionKeys,
    server: SocketAddr,
    region: RegionId,
    config: &SessionConfig,
) -> SessionHost {
    SessionHost::new(
        protocol_id,
        keys.token_key,
        keys.join_key.clone(),
        server,
        region,
        config.token_expiry_s,
        SESSION_TOKEN_TIMEOUT_S,
    )
}

fn session_status(err: SessionError) -> Status {
    Status::new(tonic::Code::from(err.code() as i32), err.message())
}

/// Private sessions over one store.
#[derive(Clone)]
pub struct SessionsService {
    store: Arc<dyn SocialStore>,
    clock: Arc<dyn Clock>,
    fleet_config: FleetConfig,
}

impl SessionsService {
    /// The service over `store`, with the store's fleet settings.
    pub fn new(store: Arc<dyn SocialStore>, clock: Arc<dyn Clock>) -> Self {
        Self {
            fleet_config: store.fleet_config(),
            store,
            clock,
        }
    }

    /// The service with the fleet settings `config` in place of the store's.
    pub fn with_fleet_config(mut self, config: FleetConfig) -> Self {
        self.fleet_config = config;
        self
    }

    /// Runs one rule for `caller` under the store's lock.
    fn run<R>(
        &self,
        caller: euc_online::AccountId,
        f: impl FnOnce(
            &mut euc_online::social::Social,
            &SessionHost,
            &mut MintLimits,
        ) -> Result<R, SessionError>,
    ) -> Result<R, Status> {
        let mut f = Some(f);
        let mut out = None;
        self.store
            .sessions(caller, &mut |social, host, limits| {
                if let Some(f) = f.take() {
                    out = Some(f(social, host, limits));
                }
            })
            .map_err(store_status)?;
        out.ok_or_else(|| Status::internal("internal error"))?
            .map_err(session_status)
    }
}

fn random_u64() -> Result<u64, Status> {
    let mut bytes = [0u8; 8];
    // Ids and keys are secret randomness by design; a service has no tick.
    #[allow(clippy::disallowed_methods)]
    getrandom::fill(&mut bytes).map_err(|_| Status::internal("internal error"))?;
    Ok(u64::from_le_bytes(bytes))
}

/// How often a join waiting on its session's allocation looks again.
const JOIN_POLL: Duration = Duration::from_millis(50);
/// The refusal of a join whose transport the service does not know (ONLN-31).
const BAD_TRANSPORT: &str = "unknown transport";

/// What one locked step of a join did.
enum JoinStep {
    /// The caller has a token for the session's server.
    Joined(ServerAllocation),
    /// The caller started the session's allocation, ticket and request.
    Allocate(u64, AllocationRequest),
    /// Another join's allocation is running.
    Wait,
}

/// One join under the store's lock: the membership check, then by the session's placement a
/// mint for its server (both buckets, the mint and `players` in one step, as in ONLN-04), a
/// wait, or the start of its allocation, charged to the caller first (ruling R3.3).
#[allow(clippy::too_many_arguments)]
fn join_step(
    s: &mut euc_online::social::Social,
    host: &SessionHost,
    limits: &mut MintLimits,
    placements: &mut Placements,
    caller: euc_online::AccountId,
    id: SessionId,
    client: ClientId,
    transport: PlayTransport,
    now_ms: u64,
    started: bool,
) -> Result<JoinStep, Status> {
    let session = s
        .joinable_session(caller, id, now_ms / 1000)
        .map_err(session_status)?;
    match placements.get(id) {
        Some(Placement::Allocated(server)) => {
            // A browser client reaches the server only through its gateway: refused, before
            // anything is minted, where the server has none (ONLN-31).
            let web_gateway = match transport {
                PlayTransport::Udp => None,
                PlayTransport::WebTransport => Some(
                    server
                        .web_gateway
                        .clone()
                        .ok_or_else(|| Status::failed_precondition(NO_WEB_GATEWAY))?,
                ),
            };
            let token = limits
                .mint_for(host, server.endpoint, caller, id, client, now_ms)
                .map_err(session_status)?;
            s.add_player(caller, id);
            Ok(JoinStep::Joined(ServerAllocation {
                region: session.region,
                endpoint: server.endpoint,
                token,
                resource_class: ResourceClass(String::new()),
                image: server.image,
                web_gateway,
            }))
        }
        Some(Placement::Allocating { .. }) => Ok(JoinStep::Wait),
        // The allocation this call started failed: the next call tries again.
        None if started => Err(Status::unavailable(NO_SERVER)),
        None => {
            if !placements.charge(caller, now_ms / 1000) {
                return Err(Status::resource_exhausted(TOO_MANY_ALLOCATIONS));
            }
            let ticket = placements.start(id);
            Ok(JoinStep::Allocate(
                ticket,
                AllocationRequest {
                    session: id,
                    region: session.region,
                    join_key: host.session_join_key(id),
                },
            ))
        }
    }
}

impl SessionsService {
    /// Runs allocation `ticket` on its own task, outside the lock and past the call that
    /// started it, bounded by `online.allocation_timeout_s`, then stores its server, or
    /// releases one whose session ended meanwhile.
    /// Returns whether it finished in this call: a static fleet's always does.
    async fn allocate(&self, ticket: u64, request: AllocationRequest) -> bool {
        let Some(fleet) = self.store.fleet() else {
            return false;
        };
        let store = self.store.clone();
        let timeout = self.fleet_config.allocation_timeout;
        let inline = fleet.is_static();
        let task = async move {
            let server = match tokio::time::timeout(timeout, fleet.allocate(&request)).await {
                Ok(Ok(server)) => Some(server),
                Ok(Err(err)) => {
                    tracing::warn!(%err, "a session's allocation failed");
                    None
                }
                Err(_) => {
                    tracing::warn!("a session's allocation timed out");
                    None
                }
            };
            let session = request.session;
            drop(request);
            if let Ok(Some(orphan)) = store.finish_allocation(session, ticket, server) {
                release_with_retry(fleet, orphan).await;
            }
        };
        if inline {
            task.await;
        } else {
            tokio::spawn(task);
        }
        inline
    }

    /// Releases the servers of sessions that ended, each once, outside the lock.
    pub fn release_ended(&self) {
        release_ended(&*self.store);
    }
}

/// Releases what [`release_ended`] finds every `every`, for sessions that end outside a
/// `Sessions` call: a party's end, a deletion, an idle sweep.
pub async fn release_loop(store: Arc<dyn SocialStore>, every: Duration) {
    let mut tick = tokio::time::interval(every);
    loop {
        tick.tick().await;
        release_ended(&*store);
    }
}

/// Releases the servers of sessions that ended in `store`, each once, on their own tasks.
pub fn release_ended(store: &dyn SocialStore) {
    let released = store.take_released();
    if released.is_empty() {
        return;
    }
    if let Some(fleet) = store.fleet() {
        for server in released {
            tokio::spawn(release_with_retry(fleet.clone(), server));
        }
    }
}

#[tonic::async_trait]
impl Sessions for SessionsService {
    async fn create_private_session(
        &self,
        request: Request<wire::CreatePrivateSessionRequest>,
    ) -> Result<Response<wire::CreatePrivateSessionResponse>, Status> {
        let caller = caller(&request)?;
        let mode = ModeId(request.get_ref().mode);
        let mut id = [0u8; 16];
        // Ids and keys are secret randomness by design; a service has no tick.
        #[allow(clippy::disallowed_methods)]
        getrandom::fill(&mut id).map_err(|_| Status::internal("internal error"))?;
        let id = SessionId(u128::from_le_bytes(id));
        let now_s = self.clock.now_s();
        let requested = &request.get_ref().region;
        let session = self.run(caller, |s, host, _| {
            // The region first: one fixed answer for an unknown id, whoever asks (ONLN-15).
            let region = host.pick_region(requested)?;
            s.create_private_session(caller, id, mode, region, now_s)
        })?;
        Ok(Response::new(wire::CreatePrivateSessionResponse {
            session: Some((&session).into()),
        }))
    }

    async fn join_session(
        &self,
        request: Request<wire::JoinSessionRequest>,
    ) -> Result<Response<wire::ServerAllocation>, Status> {
        let caller = caller(&request)?;
        let id = id128_from_wire(&request.get_ref().session, "session")
            .map(SessionId)
            .map_err(|_| Status::invalid_argument(BAD_ID))?;
        let transport = euc_online::play_transport(request.get_ref().transport)
            .map_err(|_| Status::invalid_argument(BAD_TRANSPORT))?;
        // The connection id is per token, never the account: the join token is what tells the
        // server which account a connection is.
        let client = ClientId(random_u64()?);
        let waited_until = tokio::time::Instant::now() + self.fleet_config.join_wait;
        // Whether this call started the session's allocation: if its placement is gone again,
        // that allocation failed.
        let mut started = false;
        loop {
            let now_ms = self.clock.now_ms();
            let mut step = None;
            self.store
                .placements(caller, &mut |s, host, limits, placements| {
                    step = Some(join_step(
                        s, host, limits, placements, caller, id, client, transport, now_ms, started,
                    ));
                })
                .map_err(store_status)?;
            match step.ok_or_else(|| Status::internal("internal error"))?? {
                JoinStep::Joined(allocation) => {
                    self.release_ended();
                    return Ok(Response::new((&allocation).into()));
                }
                JoinStep::Allocate(ticket, request) => {
                    started = true;
                    // A static fleet answers at once: look again without waiting.
                    if self.allocate(ticket, request).await {
                        continue;
                    }
                }
                JoinStep::Wait => {}
            }
            // The allocation runs on its own; wait for it, bounded, then tell the caller to try
            // again (ruling R3.5): the server is stored for the retry either way.
            if tokio::time::Instant::now() >= waited_until {
                return Err(Status::unavailable(STARTING));
            }
            tokio::time::sleep(JOIN_POLL).await;
        }
    }

    async fn get_session(
        &self,
        request: Request<wire::GetSessionRequest>,
    ) -> Result<Response<wire::GetSessionResponse>, Status> {
        let caller = caller(&request)?;
        let charged = charged(&request);
        let now_s = self.clock.now_s();
        // A read: charged to the caller's read bucket first, under the same lock (ONLN-16),
        // unless the authenticator already charged it (ONLN-17).
        let session = self
            .run(caller, |s, _, _| {
                let charge = if charged {
                    Ok(())
                } else {
                    s.charge_read(caller, now_s)
                };
                Ok(charge.map(|()| s.session(caller, now_s)))
            })?
            .map_err(|err| Status::new(tonic::Code::from(err.code() as i32), err.message()))?;
        Ok(Response::new(wire::GetSessionResponse {
            session: session.as_ref().map(Into::into),
        }))
    }

    async fn end_session(
        &self,
        request: Request<wire::EndSessionRequest>,
    ) -> Result<Response<wire::EndSessionResponse>, Status> {
        let caller = caller(&request)?;
        let now_s = self.clock.now_s();
        self.run(caller, |s, _, _| s.end_session(caller, now_s).map(drop))?;
        self.release_ended();
        Ok(Response::new(wire::EndSessionResponse {}))
    }
}

/// The fleet's regions and their beacons (ONLN-15), from the session host's configuration.
#[derive(Clone)]
pub struct RegionsService {
    store: Arc<dyn SocialStore>,
    clock: Arc<dyn Clock>,
}

impl RegionsService {
    pub fn new(store: Arc<dyn SocialStore>, clock: Arc<dyn Clock>) -> Self {
        Self { store, clock }
    }
}

#[tonic::async_trait]
impl crate::wire::regions_server::Regions for RegionsService {
    async fn list_regions(
        &self,
        request: Request<wire::ListRegionsRequest>,
    ) -> Result<Response<wire::ListRegionsResponse>, Status> {
        let caller = caller(&request)?;
        let charged = charged(&request);
        let now_s = self.clock.now_s();
        let mut out = None;
        self.store
            .sessions(caller, &mut |social, host, _| {
                // A read: charged to the caller's read bucket first (ONLN-16), unless the
                // authenticator already charged it (ONLN-17).
                let charge = if charged {
                    Ok(())
                } else {
                    social.charge_read(caller, now_s)
                };
                out = Some(charge.map(|()| host.list_regions()));
            })
            .map_err(store_status)?;
        out.ok_or_else(|| Status::internal("internal error"))?
            .map(Response::new)
            .map_err(|err| Status::new(tonic::Code::from(err.code() as i32), err.message()))
    }
}
