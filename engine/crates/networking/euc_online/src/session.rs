//! Private sessions and connect-token minting (ONLN-04), as plain data: the caller passes the
//! time, fresh ids and client ids, so the service (`euc_online_svc`, under its store's one lock)
//! and [`crate::FakeOnline`] follow the same rules. Rulings: reviews/onln04-expansion-review.md.
//!
//! - **The party is the access list.** A party's leader creates its one private session; a
//!   current member joins it and is given a connect token for the server it names, with a join
//!   token ([`crate::join`]) in its `user_data`. A member who leaves can no longer join, and the
//!   session ends in the same step as its party. Everyone else gets the one answer
//!   [`NO_SUCH_SESSION`], so no reply says whether a session exists.
//! - **The 30 s window.** A token minted before a member leaves, or before `EndSession`, stays
//!   valid until it expires (at most `net.token_expiry_s`). The services cannot recall it;
//!   ending a running server's session is ONLN-05's deallocation.
//! - **`players`** lists the party members given a join token, not the accounts connected,
//!   each once, at most the session's `player_cap`. Account deletion removes the account.
//! - **Minting** goes through one function, [`MintLimits::mint`], for every path: `JoinSession`
//!   now and the matchmaker's `Accept` later. It charges the account's bucket and the server's
//!   before anything is built. The per-server rate is held within half of transport's used-token
//!   cache ([`MintConfig::check`]), so legitimate minting can never fill a server's cache
//!   (reviews/tran13-expansion-review.md).

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;

use euc_transport::{ClientId, ConnectToken, Key, TokenMinter};

use crate::join::{JoinKey, JoinToken, SessionJoinKey};
use crate::social::Social;
use crate::{
    wire, AccountId, ModeId, PartyId, RegionId, RegionTable, Session, SessionId, StatusCode,
};

/// The one answer to a join of a session the caller may not see: it never existed, it ended,
/// the caller is not a member of its party, or the caller is in no party.
pub const NO_SUCH_SESSION: &str = "no such session";
/// The refusal of a WebTransport join or match where the server has no gateway (ONLN-31):
/// `FailedPrecondition`.
pub const NO_WEB_GATEWAY: &str = "no WebTransport gateway in this region";
/// The refusal of a join or match whose transport is not one the services know (ONLN-31):
/// `InvalidArgument`, before anything is allocated or minted.
pub const UNKNOWN_TRANSPORT: &str = "unknown transport";
/// A private session's tick rate until the game's mode settings reach the services (ONLN-05).
pub const PRIVATE_SESSION_TICK_HZ: u16 = 60;

/// The setting the per-account mint rate is read from.
pub const MINT_PER_ACCOUNT_KEY: &str = "online.mint_per_account";
/// The setting the per-server mint rate is read from.
pub const MINT_PER_SERVER_KEY: &str = "online.mint_per_server_s";
/// `online.mint_per_account`'s default and range, in tokens a minute.
pub const DEFAULT_MINT_PER_ACCOUNT: u32 = 6;
pub const MINT_PER_ACCOUNT_RANGE: std::ops::RangeInclusive<u32> = 1..=60;
/// `online.mint_per_server_s`'s default and range, in tokens a second.
pub const DEFAULT_MINT_PER_SERVER_S: u32 = 200;
pub const MINT_PER_SERVER_RANGE: std::ops::RangeInclusive<u32> = 1..=1000;
/// Half of transport's used-token cache (65,536 ids, TRAN-13): the most tokens one server's
/// bucket may let live at once.
pub const MINT_CACHE_BOUND: u64 = 32_768;
/// The most account buckets held at once.
pub const MAX_ACCOUNT_BUCKETS: usize = 65_536;

/// Why a session call was refused. Each maps to one gRPC status and one fixed message, which
/// never names an account, a party, a session or which case applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionError {
    /// `NotFound` [`NO_SUCH_SESSION`]: every join the caller may not make.
    NotFound,
    /// `FailedPrecondition` "not in a party": create or end with no party.
    NotInParty,
    /// `PermissionDenied`: create or end by a member who does not lead.
    NotLeader,
    /// `FailedPrecondition`: the session already lists `player_cap` members (the cap was
    /// raised after it was made).
    Full,
    /// `ResourceExhausted`: the account's mint bucket is empty, or the bucket map is full of
    /// live buckets.
    AccountLimit,
    /// `ResourceExhausted`: the server's mint bucket is empty.
    ServerLimit,
    /// `Internal`: the token could not be built.
    Internal,
    /// `InvalidArgument` [`UNKNOWN_REGION`](crate::UNKNOWN_REGION): a session asked for in a
    /// region the services do not list, whatever the id was.
    UnknownRegion,
}

impl SessionError {
    /// The one message a status for this error carries.
    pub fn message(self) -> &'static str {
        match self {
            SessionError::NotFound => NO_SUCH_SESSION,
            SessionError::NotInParty => "not in a party",
            SessionError::NotLeader => "only the leader can do that",
            SessionError::Full => "the session is full",
            SessionError::AccountLimit => "too many join requests for this account; try again soon",
            SessionError::ServerLimit => "too many join requests for this server; try again soon",
            SessionError::Internal => "internal error",
            SessionError::UnknownRegion => crate::UNKNOWN_REGION,
        }
    }

    /// The gRPC status code for this error.
    pub fn code(self) -> StatusCode {
        match self {
            SessionError::NotFound => StatusCode::NotFound,
            SessionError::NotInParty | SessionError::Full => StatusCode::FailedPrecondition,
            SessionError::NotLeader => StatusCode::PermissionDenied,
            SessionError::AccountLimit | SessionError::ServerLimit => StatusCode::ResourceExhausted,
            SessionError::Internal => StatusCode::Internal,
            SessionError::UnknownRegion => StatusCode::InvalidArgument,
        }
    }
}

/// The private sessions, by the party that owns each. Held inside [`Social`], so a party's end
/// and its session's end are one step.
#[derive(Clone, Debug, Default)]
pub struct Sessions {
    by_party: BTreeMap<PartyId, Session>,
    party_of: BTreeMap<SessionId, PartyId>,
    /// Sessions ended since the last [`Social::take_ended`], so the services can release each
    /// one's server outside the lock (ONLN-05).
    ended: Vec<SessionId>,
}

impl Sessions {
    /// Ends `party`'s session, if it has one, and returns it.
    pub(crate) fn end(&mut self, party: PartyId) -> Option<Session> {
        let session = self.by_party.remove(&party)?;
        self.party_of.remove(&session.id);
        self.ended.push(session.id);
        Some(session)
    }

    /// Removes a deleted account from every session's `players`.
    pub(crate) fn remove_player(&mut self, account: AccountId) {
        for s in self.by_party.values_mut() {
            s.players.retain(|p| *p != account);
        }
    }

    /// Sessions held, for tests.
    pub fn len(&self) -> usize {
        self.by_party.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_party.is_empty()
    }
}

impl Social {
    /// The caller's party's private session: the existing one, or a new one with id `id` (a
    /// fresh random id the caller drew), mode `mode`, in fleet region `region`. Only the leader
    /// may call it. `player_cap` is the party cap and `players` starts empty.
    pub fn create_private_session(
        &mut self,
        caller: AccountId,
        id: SessionId,
        mode: ModeId,
        region: RegionId,
        now_s: u64,
    ) -> Result<Session, SessionError> {
        self.enter(caller, now_s);
        let party = self.party_of(caller).ok_or(SessionError::NotInParty)?;
        if self.leader(party) != Some(caller) {
            return Err(SessionError::NotLeader);
        }
        if let Some(existing) = self.sessions.by_party.get(&party) {
            return Ok(existing.clone());
        }
        let session = Session {
            id,
            mode,
            region,
            tick_hz: PRIVATE_SESSION_TICK_HZ,
            player_cap: self.cap() as u16,
            players: Vec::new(),
        };
        self.sessions.party_of.insert(id, party);
        self.sessions.by_party.insert(party, session.clone());
        Ok(session)
    }

    /// The session `id`, if the caller may join it: it exists and the caller is a current member
    /// of the party that owns it. Every other case is [`SessionError::NotFound`].
    pub fn joinable_session(
        &mut self,
        caller: AccountId,
        id: SessionId,
        now_s: u64,
    ) -> Result<Session, SessionError> {
        self.enter(caller, now_s);
        let mine = self.party_of(caller).ok_or(SessionError::NotFound)?;
        if self.sessions.party_of.get(&id) != Some(&mine) {
            return Err(SessionError::NotFound);
        }
        let session = &self.sessions.by_party[&mine];
        if !session.players.contains(&caller) && self.full(session, mine) {
            return Err(SessionError::Full);
        }
        Ok(session.clone())
    }

    /// Whether `session` lists `player_cap` current members already.
    fn full(&self, session: &Session, party: PartyId) -> bool {
        let members = session
            .players
            .iter()
            .filter(|p| self.party_of(**p) == Some(party))
            .count();
        members >= usize::from(session.player_cap)
    }

    /// Records that `caller` was given a join token for session `id`, which
    /// [`Social::joinable_session`] allowed in the same locked step. `players` keeps the
    /// party's current members, each once.
    pub fn add_player(&mut self, caller: AccountId, id: SessionId) {
        let Some(party) = self.sessions.party_of.get(&id).copied() else {
            return;
        };
        let members: BTreeSet<AccountId> = self
            .sessions
            .by_party
            .get(&party)
            .map(|s| {
                s.players
                    .iter()
                    .copied()
                    .filter(|p| self.party_of(*p) == Some(party))
                    .collect()
            })
            .unwrap_or_default();
        let session = self.sessions.by_party.get_mut(&party).expect("listed");
        session.players.retain(|p| members.contains(p));
        if !session.players.contains(&caller) {
            session.players.push(caller);
        }
    }

    /// The caller's party's session, if it has one.
    pub fn session(&mut self, caller: AccountId, now_s: u64) -> Option<Session> {
        self.enter(caller, now_s);
        let party = self.party_of(caller)?;
        self.sessions.by_party.get(&party).cloned()
    }

    /// The leader ends the caller's party's session; `Ok(None)` if it has none. Returns the
    /// session as it ended.
    pub fn end_session(
        &mut self,
        caller: AccountId,
        now_s: u64,
    ) -> Result<Option<Session>, SessionError> {
        self.enter(caller, now_s);
        let party = self.party_of(caller).ok_or(SessionError::NotInParty)?;
        if self.leader(party) != Some(caller) {
            return Err(SessionError::NotLeader);
        }
        Ok(self.sessions.end(party))
    }

    /// `account`'s live session, for its export. Not a call, so not activity.
    pub fn session_export(&mut self, account: AccountId, now_s: u64) -> Option<Session> {
        let party = self.live_party_of(account, now_s)?;
        self.sessions.by_party.get(&party).cloned()
    }

    /// The sessions that ended since the last call, each once, in the order they ended: by
    /// `EndSession`, the party's end, a deletion or an idle sweep.
    pub fn take_ended(&mut self) -> Vec<SessionId> {
        std::mem::take(&mut self.sessions.ended)
    }

    /// Whether session `id` is live.
    pub fn session_live(&self, id: SessionId) -> bool {
        self.sessions.party_of.contains_key(&id)
    }

    /// The sessions held, for tests.
    #[doc(hidden)]
    pub fn sessions(&self) -> &Sessions {
        &self.sessions
    }
}

/// The two mint limits, as the settings give them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MintConfig {
    /// `online.mint_per_account`: tokens one account may be minted a minute, with a burst of the
    /// same.
    pub per_account_min: u32,
    /// `online.mint_per_server_s`: tokens a second for one dedicated server, with a burst of
    /// twice this.
    pub per_server_s: u32,
}

impl Default for MintConfig {
    fn default() -> Self {
        Self {
            per_account_min: DEFAULT_MINT_PER_ACCOUNT,
            per_server_s: DEFAULT_MINT_PER_SERVER_S,
        }
    }
}

impl MintConfig {
    /// Reads both keys through `get`; a missing or out-of-range value is the declared default.
    pub fn from_settings(get: impl Fn(&str) -> Option<i64>) -> Self {
        let read = |key, range: std::ops::RangeInclusive<u32>, default| {
            get(key)
                .and_then(|v| u32::try_from(v).ok())
                .filter(|v| range.contains(v))
                .unwrap_or(default)
        };
        Self {
            per_account_min: read(
                MINT_PER_ACCOUNT_KEY,
                MINT_PER_ACCOUNT_RANGE,
                DEFAULT_MINT_PER_ACCOUNT,
            ),
            per_server_s: read(
                MINT_PER_SERVER_KEY,
                MINT_PER_SERVER_RANGE,
                DEFAULT_MINT_PER_SERVER_S,
            ),
        }
    }

    fn server_burst(&self) -> u64 {
        2 * u64::from(self.per_server_s)
    }

    /// The startup check: a server's bucket must not let more tokens live at once than half of
    /// transport's used-token cache, `rate × token_expiry_s + burst ≤ 32,768`, so a server's
    /// cache can never fill with tokens the services minted.
    pub fn check(&self, token_expiry_s: u64) -> Result<(), String> {
        let live = u64::from(self.per_server_s)
            .saturating_mul(token_expiry_s)
            .saturating_add(self.server_burst());
        if live > MINT_CACHE_BOUND {
            return Err(format!(
                "online.mint_per_server_s {} × net.token_expiry_s {} + a burst of {} is {}, over {} (half of a server's used-token cache); lower the rate or the lifetime",
                self.per_server_s,
                token_expiry_s,
                self.server_burst(),
                live,
                MINT_CACHE_BOUND
            ));
        }
        Ok(())
    }
}

/// A token bucket counted in token-milliseconds, so every rate is exact: one token is
/// `period_ms` units and each millisecond adds `rate` units, up to `burst` tokens.
#[derive(Clone, Copy, Debug)]
struct Bucket {
    units: u64,
    at_ms: u64,
}

#[derive(Clone, Copy, Debug)]
struct Rate {
    per_period: u64,
    period_ms: u64,
    burst: u64,
}

impl Rate {
    fn full(&self) -> u64 {
        self.burst * self.period_ms
    }

    /// Milliseconds an empty bucket takes to fill.
    fn fill_ms(&self) -> u64 {
        self.full().div_ceil(self.per_period)
    }

    fn fresh(&self, now_ms: u64) -> Bucket {
        Bucket {
            units: self.full(),
            at_ms: now_ms,
        }
    }

    fn refill(&self, b: &mut Bucket, now_ms: u64) {
        let elapsed = now_ms.saturating_sub(b.at_ms);
        b.units = b
            .units
            .saturating_add(elapsed.saturating_mul(self.per_period))
            .min(self.full());
        b.at_ms = b.at_ms.max(now_ms);
    }

    fn has_token(&self, b: &Bucket) -> bool {
        b.units >= self.period_ms
    }
}

/// Why a mint was refused.
pub type MintError = SessionError;

/// What a mint names: the server's connect-token key and address, the master join key, and the
/// tokens' lifetime and timeout. The keys never leave it: `Debug` shows neither.
#[derive(Clone, Debug)]
pub struct SessionHost {
    minter: TokenMinter,
    join_key: JoinKey,
    /// The one dedicated server private sessions name until ONLN-05's fleet allocates them.
    pub server: SocketAddr,
    /// Its fleet region, and the region a session gets when its maker names none.
    pub region: RegionId,
    /// The fleet's regions with their beacons (ONLN-15), `region` first; `None` for a dev run
    /// with one server and no beacon, which lists no region and accepts only `region`.
    regions: Option<RegionTable>,
    /// `net.token_expiry_s`.
    pub token_lifetime_s: u64,
    /// The connection timeout minted into tokens.
    pub token_timeout_s: u16,
}

impl SessionHost {
    pub fn new(
        protocol_id: u64,
        token_key: Key,
        join_key: JoinKey,
        server: SocketAddr,
        region: RegionId,
        token_lifetime_s: u64,
        token_timeout_s: u16,
    ) -> Self {
        Self {
            minter: TokenMinter::new(protocol_id, token_key),
            join_key,
            server,
            region,
            regions: None,
            token_lifetime_s,
            token_timeout_s,
        }
    }

    /// Names the fleet's regions. The first becomes [`Self::region`], the default.
    pub fn with_regions(mut self, regions: RegionTable) -> Self {
        self.region = regions.first().clone();
        self.regions = Some(regions);
        self
    }

    /// What `ListRegions` answers: the configured regions in order, or none.
    pub fn list_regions(&self) -> wire::ListRegionsResponse {
        self.regions
            .as_ref()
            .map_or_else(wire::ListRegionsResponse::default, RegionTable::to_wire)
    }

    /// The region a new session runs in ([`RegionTable::pick`]): `requested` when it is
    /// configured, the default when it is empty, and [`SessionError::UnknownRegion`] otherwise.
    pub fn pick_region(&self, requested: &str) -> Result<RegionId, SessionError> {
        match &self.regions {
            Some(table) => table
                .pick(requested)
                .map_err(|_| SessionError::UnknownRegion),
            None if requested.is_empty() || requested == self.region.0 => Ok(self.region.clone()),
            None => Err(SessionError::UnknownRegion),
        }
    }

    /// The key the server hosting `session` checks join tokens with, which the fleet hands it
    /// at allocation (ONLN-05). The master join key never leaves the host.
    pub fn session_join_key(&self, session: SessionId) -> SessionJoinKey {
        self.join_key.session_key(session)
    }
}

/// The mint buckets: one per account, at most [`MAX_ACCOUNT_BUCKETS`], and one per server.
#[derive(Clone, Debug)]
pub struct MintLimits {
    config: MintConfig,
    account_rate: Rate,
    server_rate: Rate,
    accounts: BTreeMap<AccountId, (Bucket, u64)>,
    /// (last touch, account), oldest first.
    touched: BTreeSet<(u64, AccountId)>,
    servers: BTreeMap<SocketAddr, Bucket>,
    max_accounts: usize,
}

impl MintLimits {
    pub fn new(config: MintConfig) -> Self {
        Self::with_account_cap(config, MAX_ACCOUNT_BUCKETS)
    }

    /// Limits whose account map holds at most `max_accounts` buckets (tests).
    #[doc(hidden)]
    pub fn with_account_cap(config: MintConfig, max_accounts: usize) -> Self {
        let per_account = u64::from(config.per_account_min.max(1));
        let per_server = u64::from(config.per_server_s.max(1));
        Self {
            config,
            account_rate: Rate {
                per_period: per_account,
                period_ms: 60_000,
                burst: per_account,
            },
            server_rate: Rate {
                per_period: per_server,
                period_ms: 1_000,
                burst: 2 * per_server,
            },
            accounts: BTreeMap::new(),
            touched: BTreeSet::new(),
            servers: BTreeMap::new(),
            max_accounts: max_accounts.max(1),
        }
    }

    pub fn config(&self) -> MintConfig {
        self.config
    }

    /// The one mint function, for every path. Charges `account`'s bucket and `host.server`'s
    /// (both are checked before either is charged), then mints a connect token for `client`
    /// naming `host.server`, created at `now_ms` and living `host.token_lifetime_s`, with a join
    /// token for `session` and `account` that expires with it. A refusal mints nothing.
    pub fn mint(
        &mut self,
        host: &SessionHost,
        account: AccountId,
        session: SessionId,
        client: ClientId,
        now_ms: u64,
    ) -> Result<ConnectToken, MintError> {
        self.mint_for(host, host.server, account, session, client, now_ms)
    }

    /// [`MintLimits::mint`] for a token naming `server`, the server the fleet allocated to
    /// `session` (ONLN-05), charged to that server's own bucket.
    pub fn mint_for(
        &mut self,
        host: &SessionHost,
        server: SocketAddr,
        account: AccountId,
        session: SessionId,
        client: ClientId,
        now_ms: u64,
    ) -> Result<ConnectToken, MintError> {
        self.charge(account, server, now_ms)?;
        let created = now_ms / 1000;
        let expires = created.saturating_add(host.token_lifetime_s);
        let user_data = JoinToken::seal(
            &host.join_key.session_key(session),
            account,
            client,
            expires,
        );
        host.minter
            .mint_random(
                client,
                &[server],
                created,
                host.token_lifetime_s,
                host.token_timeout_s,
                user_data,
            )
            .map_err(|_| SessionError::Internal)
    }

    /// Takes one token from `account`'s bucket and one from `server`'s, or neither.
    fn charge(
        &mut self,
        account: AccountId,
        server: SocketAddr,
        now_ms: u64,
    ) -> Result<(), MintError> {
        let mut account_bucket = match self.accounts.get(&account) {
            Some((b, _)) => *b,
            None => {
                if self.accounts.len() >= self.max_accounts && !self.evict_one(now_ms) {
                    return Err(SessionError::AccountLimit);
                }
                self.account_rate.fresh(now_ms)
            }
        };
        self.account_rate.refill(&mut account_bucket, now_ms);
        let mut server_bucket = self
            .servers
            .get(&server)
            .copied()
            .unwrap_or_else(|| self.server_rate.fresh(now_ms));
        self.server_rate.refill(&mut server_bucket, now_ms);
        let account_ok = self.account_rate.has_token(&account_bucket);
        let server_ok = self.server_rate.has_token(&server_bucket);
        if account_ok && server_ok {
            account_bucket.units -= self.account_rate.period_ms;
            server_bucket.units -= self.server_rate.period_ms;
        }
        self.touch(account, account_bucket, now_ms);
        self.servers.insert(server, server_bucket);
        match (account_ok, server_ok) {
            (false, _) => Err(SessionError::AccountLimit),
            (true, false) => Err(SessionError::ServerLimit),
            (true, true) => Ok(()),
        }
    }

    fn touch(&mut self, account: AccountId, bucket: Bucket, now_ms: u64) {
        if let Some((_, last)) = self.accounts.get(&account) {
            self.touched.remove(&(*last, account));
        }
        self.accounts.insert(account, (bucket, now_ms));
        self.touched.insert((now_ms, account));
    }

    /// Evicts the least recently touched account bucket if it is full at `now_ms`: untouched for
    /// at least the time an empty bucket takes to fill. Never a live bucket.
    fn evict_one(&mut self, now_ms: u64) -> bool {
        let Some(&(last, account)) = self.touched.first() else {
            return false;
        };
        if now_ms.saturating_sub(last) < self.account_rate.fill_ms() {
            return false;
        }
        self.touched.remove(&(last, account));
        self.accounts.remove(&account);
        true
    }

    /// Drops every bucket that is full at `now_ms`; refusals are unchanged by it.
    pub fn sweep(&mut self, now_ms: u64) {
        let fill = self.account_rate.fill_ms();
        while let Some(&(last, account)) = self.touched.first() {
            if now_ms.saturating_sub(last) < fill {
                break;
            }
            self.touched.remove(&(last, account));
            self.accounts.remove(&account);
        }
        let rate = self.server_rate;
        self.servers.retain(|_, b| {
            rate.refill(b, now_ms);
            b.units < rate.full()
        });
    }

    /// Drops `server`'s bucket, when the fleet released it (ONLN-05): an address a later
    /// server reuses starts with a fresh bucket, and the map holds only live servers.
    pub fn remove_server(&mut self, server: SocketAddr) {
        self.servers.remove(&server);
    }

    /// Server buckets held.
    pub fn server_buckets(&self) -> usize {
        self.servers.len()
    }

    /// Account buckets held.
    pub fn account_buckets(&self) -> usize {
        self.accounts.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::join::JOIN_KEY_ID;

    const SERVER: SocketAddr =
        SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 40_000);

    fn host() -> SessionHost {
        SessionHost::new(
            7,
            Key::derive("session test", b"token"),
            JoinKey::from_bytes(JOIN_KEY_ID, [1; 32]),
            SERVER,
            RegionId("local".into()),
            30,
            10,
        )
    }

    fn limits(per_account_min: u32, per_server_s: u32) -> MintLimits {
        MintLimits::new(MintConfig {
            per_account_min,
            per_server_s,
        })
    }

    fn mint(l: &mut MintLimits, account: u128, now_ms: u64) -> Result<(), MintError> {
        l.mint(
            &host(),
            AccountId(account),
            SessionId(1),
            ClientId(account as u64),
            now_ms,
        )
        .map(drop)
    }

    #[test]
    fn a_mint_over_the_account_limit_is_refused() {
        let mut l = limits(6, 200);
        for _ in 0..6 {
            mint(&mut l, 1, 0).unwrap();
        }
        assert_eq!(mint(&mut l, 1, 0), Err(SessionError::AccountLimit));
        // Another account is unaffected.
        mint(&mut l, 2, 0).unwrap();
    }

    #[test]
    fn a_mint_over_the_server_limit_is_refused() {
        let mut l = limits(6, 5);
        for a in 0..10 {
            mint(&mut l, 100 + a, 0).unwrap();
        }
        assert_eq!(mint(&mut l, 999, 0), Err(SessionError::ServerLimit));
        // A server refusal charges no account: 999 still has a full burst.
        for _ in 0..6 {
            l.servers.clear();
            mint(&mut l, 999, 0).unwrap();
        }
    }

    #[test]
    fn limits_refill_with_the_clock() {
        let mut l = limits(6, 200);
        for _ in 0..6 {
            mint(&mut l, 1, 0).unwrap();
        }
        assert!(mint(&mut l, 1, 9_999).is_err());
        mint(&mut l, 1, 10_000).unwrap();
        assert!(mint(&mut l, 1, 10_000).is_err());
        // Never past the burst.
        for _ in 0..6 {
            mint(&mut l, 1, 600_000).unwrap();
        }
        assert!(mint(&mut l, 1, 600_000).is_err());
        // The server's bucket: 1 a second, burst 2.
        let mut l = limits(60, 1);
        mint(&mut l, 1, 0).unwrap();
        mint(&mut l, 2, 0).unwrap();
        assert_eq!(mint(&mut l, 3, 999), Err(SessionError::ServerLimit));
        mint(&mut l, 3, 1_000).unwrap();
    }

    #[test]
    fn the_account_bucket_map_stays_bounded() {
        let mut l = MintLimits::with_account_cap(MintConfig::default(), 4);
        for a in 0..4 {
            mint(&mut l, a, 0).unwrap();
        }
        // A full bucket (untouched for a minute) is evicted to make room.
        mint(&mut l, 10, 60_000).unwrap();
        assert_eq!(l.account_buckets(), 4);
        for a in 11..100 {
            let _ = mint(&mut l, a, 10_000_000 + a as u64 * 60_000);
            assert!(l.account_buckets() <= 4);
        }
        l.sweep(u64::MAX / 2);
        assert_eq!(l.account_buckets(), 0);
    }

    #[test]
    fn the_account_bucket_map_never_resets_a_live_bucket() {
        let mut l = MintLimits::with_account_cap(MintConfig::default(), 4);
        // Every account minted within the last minute: the map is full of live buckets.
        for a in 0..4 {
            for _ in 0..6 {
                mint(&mut l, a, a as u64 * 1_000).unwrap();
            }
        }
        // A new account is refused rather than resetting any of them.
        assert_eq!(mint(&mut l, 50, 5_000), Err(SessionError::AccountLimit));
        for a in 0..4 {
            assert_eq!(
                mint(&mut l, a, 5_000),
                Err(SessionError::AccountLimit),
                "{a}"
            );
        }
        // Account 0 was touched last at 5,000 above; nothing is full until a minute after the
        // oldest touch.
        assert_eq!(mint(&mut l, 50, 64_999), Err(SessionError::AccountLimit));
        mint(&mut l, 50, 65_000).unwrap();
        assert_eq!(l.account_buckets(), 4);
    }

    #[test]
    fn the_startup_check_holds_the_cache_bound() {
        let default = MintConfig::default();
        assert!(default.check(30).is_ok(), "200 × 30 + 400 = 6,400");
        let err = default.check(300).unwrap_err();
        assert!(err.contains("60400") && err.contains("32768"), "{err}");
        // With the burst at twice the rate, 300 s allows at most 108/s: 108 × 302 = 32,616.
        let at_most = MintConfig {
            per_account_min: 6,
            per_server_s: 108,
        };
        assert!(at_most.check(300).is_ok());
        assert!(MintConfig {
            per_server_s: 109,
            ..at_most
        }
        .check(300)
        .is_err());
        assert!(
            MintConfig {
                per_server_s: 1000,
                ..at_most
            }
            .check(30)
            .is_ok(),
            "30,000 + 2,000"
        );
        assert!(MintConfig {
            per_server_s: 1000,
            ..at_most
        }
        .check(31)
        .is_err());
    }

    #[test]
    fn settings_out_of_range_read_as_the_default() {
        let read = |a: Option<i64>, s: Option<i64>| {
            MintConfig::from_settings(|k| match k {
                MINT_PER_ACCOUNT_KEY => a,
                MINT_PER_SERVER_KEY => s,
                _ => None,
            })
        };
        assert_eq!(read(None, None), MintConfig::default());
        assert_eq!(read(Some(0), Some(1001)), MintConfig::default());
        assert_eq!(
            read(Some(60), Some(1000)),
            MintConfig {
                per_account_min: 60,
                per_server_s: 1000
            }
        );
    }

    #[test]
    fn a_minted_token_carries_a_join_token_that_expires_with_it() {
        let h = host();
        let mut l = limits(6, 200);
        let token = l
            .mint(
                &h,
                AccountId(5),
                SessionId(9),
                ClientId(3),
                1_700_000_000_500,
            )
            .unwrap();
        assert_eq!(token.public.created, 1_700_000_000);
        assert_eq!(token.public.expires, 1_700_000_030);
        assert_eq!(token.public.server_addrs, [SERVER]);
    }
}
