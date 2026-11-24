//! The account store: accounts, the platform identities linked to them, profile bytes,
//! telemetry ids and auth tokens. [`MemoryStore`] holds it in memory for P3b; a database comes
//! with persistence (ONLN-09/10).
//!
//! Auth tokens are 32 random bytes that only the client holds: the store keeps each token's
//! BLAKE3 hash, so a dump of the store holds nothing a caller could send. Every operation on an
//! account runs under the store's one lock, so a write racing a deletion cannot bring data back.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

use euc_online::social::{Social, SocialExport};
use euc_online::{
    AccountId, MintConfig, MintLimits, PlatformLink, PlayerProfile, ProfileBytes, SessionHost,
    SessionId, SessionRecord, PROFILE_BYTES_MAX,
};

use crate::fleet::{Fleet, FleetConfig, FleetServer, Placements, StaticFleet};

/// How long an auth token lasts.
pub const AUTH_TOKEN_LIFE_S: u64 = 60 * 60;
/// The most live auth tokens one account holds; a login past it revokes the oldest.
pub const MAX_TOKENS_PER_ACCOUNT: usize = 16;
/// An auth token's length.
pub const AUTH_TOKEN_BYTES: usize = 32;

/// A platform identity: which platform, and the account on it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlatformIdentity {
    pub platform: String,
    pub platform_account: String,
}

/// Why the store refused. Status messages never carry what was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// No such live token, or its account is gone.
    Unauthenticated,
    /// The stored revision is not the one the write expected.
    StaleRevision,
    /// More profile bytes than [`PROFILE_BYTES_MAX`].
    TooLarge,
    /// The store failed; nothing more is said.
    Internal,
    /// Private sessions are not configured: no key files, no server to name.
    SessionsOff,
}

/// What a login returns.
#[derive(Clone, PartialEq)]
pub struct Login {
    pub profile: PlayerProfile,
    pub auth_token: [u8; AUTH_TOKEN_BYTES],
    pub telemetry_id: u64,
    /// The account's residency region, empty for none (ONLN-13).
    pub residency_region: String,
}

/// What an export returns.
#[derive(Clone, PartialEq)]
pub struct Export {
    pub profile: PlayerProfile,
    pub profile_bytes: ProfileBytes,
    pub telemetry_id: u64,
    /// Block list, party membership, presence and live invites (ONLN-03).
    pub social: SocialExport,
    /// The account's residency region, as login returns it (ONLN-13).
    pub residency_region: String,
    /// The caller's party's live private session (ONLN-04).
    pub session: Option<SessionRecord>,
}

/// What the social rules may ask about other accounts, inside the store's lock.
pub trait Directory {
    /// Whether the account is live.
    fn exists(&self, account: AccountId) -> bool;
    /// The account's display name; empty for one that is gone.
    fn name(&self, account: AccountId) -> String;
}

/// Parties, invites, presence and block lists (ONLN-03), kept by the same object as the
/// accounts under the same lock, so a deletion and a social change never interleave.
pub trait SocialStore: Send + Sync + 'static {
    /// Runs `op` on the social rules for `caller`. The caller must be a live account, checked
    /// under the lock: one deleted after the authenticator admitted its call is
    /// [`StoreError::Unauthenticated`], so nothing is written for it.
    fn social(
        &self,
        caller: AccountId,
        op: &mut dyn FnMut(&mut Social, &dyn Directory),
    ) -> Result<(), StoreError>;
    /// Deletes expired invites and presence and idle members as of `now_s`.
    fn sweep(&self, now_s: u64) -> Result<(), StoreError>;
    /// Sets the party cap, clamped to `online.party_cap`'s range; lowering it removes no one.
    fn set_party_cap(&self, cap: u32) -> Result<(), StoreError>;
    /// Runs `op` on the session rules, the session host and the mint buckets for `caller`,
    /// under the same one lock as every social and account operation (ONLN-04, R6): a join's
    /// membership check, both buckets, the mint and the `players` update are one step, and no
    /// party change, `EndSession` or deletion falls between them. The caller must be live, as
    /// for [`SocialStore::social`]. [`StoreError::SessionsOff`] when sessions are not configured.
    fn sessions(
        &self,
        caller: AccountId,
        op: &mut dyn FnMut(&mut Social, &SessionHost, &mut MintLimits),
    ) -> Result<(), StoreError>;
    /// [`SocialStore::sessions`] with the sessions' placements too (ONLN-05), under the same
    /// lock.
    fn placements(
        &self,
        caller: AccountId,
        op: &mut dyn FnMut(&mut Social, &SessionHost, &mut MintLimits, &mut Placements),
    ) -> Result<(), StoreError>;
    /// Stores what allocation `ticket` for `session` gave (`None`: it failed), under the lock,
    /// whoever's call started it. Returns a server to release now, outside the lock: one for a
    /// session that ended while it was allocated.
    fn finish_allocation(
        &self,
        session: SessionId,
        ticket: u64,
        server: Option<FleetServer>,
    ) -> Result<Option<FleetServer>, StoreError>;
    /// The servers of ended sessions, each once, to release outside the lock.
    fn take_released(&self) -> Vec<FleetServer>;
    /// Where sessions run; `None` when sessions are not configured.
    fn fleet(&self) -> Option<Arc<dyn Fleet>>;
    /// The fleet settings (`online.allocation_timeout_s`).
    fn fleet_config(&self) -> FleetConfig {
        FleetConfig::default()
    }
}

/// Where accounts live. Every call takes the time from the caller's clock.
pub trait AccountStore: SocialStore {
    /// Signs in `identity`: finds its account or makes one, and issues an auth token.
    fn login(&self, identity: &PlatformIdentity, now_s: u64) -> Result<Login, StoreError>;
    /// The account a live auth token is for.
    fn authenticate(&self, token: &[u8], now_s: u64) -> Result<AccountId, StoreError>;
    fn profile(&self, account: AccountId) -> Result<PlayerProfile, StoreError>;
    fn profile_bytes(&self, account: AccountId) -> Result<ProfileBytes, StoreError>;
    /// Writes profile bytes if the stored revision is `expected_revision`; returns the new
    /// revision and stamp, with no data.
    fn put_profile_bytes(
        &self,
        account: AccountId,
        data: Vec<u8>,
        expected_revision: u64,
        now_ms: u64,
    ) -> Result<ProfileBytes, StoreError>;
    fn export(&self, account: AccountId, now_s: u64) -> Result<Export, StoreError>;
    /// Deletes an account: profile, profile bytes, identity links and telemetry id go, and
    /// every auth token of it stops working; it leaves its party, and its invites, block list
    /// and presence go (ONLN-03), and its residency region goes (ONLN-13). Only the id and the
    /// time of deletion stay.
    fn delete(&self, account: AccountId, now_s: u64) -> Result<(), StoreError>;
}

struct Account {
    identity: PlatformIdentity,
    telemetry_id: u64,
    /// The residency region, set once when the account is made; nothing changes it (ONLN-13).
    residency_region: String,
    bytes: ProfileBytes,
    /// Hashes of this account's live tokens, oldest first.
    tokens: VecDeque<[u8; 32]>,
}

struct TokenEntry {
    account: AccountId,
    expires_s: u64,
}

#[derive(Default)]
struct State {
    identities: BTreeMap<PlatformIdentity, AccountId>,
    accounts: BTreeMap<AccountId, Account>,
    social: Social,
    /// Deleted accounts and when: the id is never issued again.
    tombstones: BTreeMap<AccountId, u64>,
    telemetry_ids: BTreeSet<u64>,
    tokens: BTreeMap<[u8; 32], TokenEntry>,
    /// The residency region new accounts get, empty for none (ONLN-13).
    residency_region: String,
    /// What private sessions name and the mint buckets (ONLN-04); none when not configured.
    sessions: Option<(SessionHost, MintLimits)>,
    /// Where sessions run, and each live session's server (ONLN-05).
    fleet: Option<Arc<dyn Fleet>>,
    fleet_config: FleetConfig,
    placements: Placements,
}

impl State {
    /// Ends the placements of the sessions that ended in the last operation: their servers are
    /// queued for release, and a released server's mint bucket goes with it.
    fn settle(&mut self) {
        let ended = self.social.take_ended();
        if ended.is_empty() {
            return;
        }
        let freed = self.placements.end(&ended);
        if let Some((_, limits)) = self.sessions.as_mut() {
            for server in freed {
                limits.remove_server(server);
            }
        }
    }
}

/// A residency region that is not a region id ([`euc_online::valid_residency_region`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadRegion(pub String);

impl std::fmt::Display for BadRegion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:?} is not a residency region id (1 to 16 of a-z, 0-9 and -, not starting with -)",
            self.0
        )
    }
}

impl std::error::Error for BadRegion {}

/// The store in memory.
#[derive(Default)]
pub struct MemoryStore {
    state: Mutex<State>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// A store whose parties hold at most `cap` members (`online.party_cap`, clamped to its
    /// range).
    pub fn with_party_cap(cap: u32) -> Self {
        Self {
            state: Mutex::new(State {
                social: Social::new(cap),
                ..State::default()
            }),
        }
    }

    /// The residency region new accounts get (the dev binary's `--residency-region`). Empty
    /// means none; anything else must be a region id, or it is refused. Accounts keep the region
    /// they were made with.
    pub fn with_residency_region(self, region: &str) -> Result<Self, BadRegion> {
        if !region.is_empty() && !euc_online::valid_residency_region(region) {
            return Err(BadRegion(region.to_string()));
        }
        let mut state = self.state.into_inner().unwrap_or_else(|p| p.into_inner());
        state.residency_region = region.to_string();
        Ok(Self {
            state: Mutex::new(state),
        })
    }

    /// Changes the residency region accounts made from now on get, as
    /// [`MemoryStore::with_residency_region`]; accounts already made keep theirs. For tests and
    /// dev runs that model a service restarted with another value.
    pub fn set_residency_region(&self, region: &str) -> Result<(), BadRegion> {
        if !region.is_empty() && !euc_online::valid_residency_region(region) {
            return Err(BadRegion(region.to_string()));
        }
        if let Ok(mut state) = self.lock() {
            state.residency_region = region.to_string();
        }
        Ok(())
    }

    /// Turns private sessions on: they name `host`, and minting is limited by `mint`.
    pub fn with_sessions(self, host: SessionHost, mint: MintConfig) -> Self {
        let mut state = self.state.into_inner().unwrap_or_else(|p| p.into_inner());
        let fleet: Arc<dyn Fleet> = Arc::new(StaticFleet::new(host.server));
        state.sessions = Some((host, MintLimits::new(mint)));
        state.placements.shared_server = fleet.is_static();
        state.fleet = Some(fleet);
        Self {
            state: Mutex::new(state),
        }
    }

    /// Sessions run where `fleet` allocates them (ONLN-05), in place of the session host's one
    /// server. Call after [`MemoryStore::with_sessions`].
    pub fn with_fleet(self, fleet: Arc<dyn Fleet>) -> Self {
        let mut state = self.state.into_inner().unwrap_or_else(|p| p.into_inner());
        state.placements.shared_server = fleet.is_static();
        state.fleet = Some(fleet);
        Self {
            state: Mutex::new(state),
        }
    }

    /// The fleet settings sessions use, read from the game's saved values at start.
    pub fn with_fleet_config(self, config: FleetConfig) -> Self {
        let mut state = self.state.into_inner().unwrap_or_else(|p| p.into_inner());
        state.fleet_config = config;
        Self {
            state: Mutex::new(state),
        }
    }

    /// Live placements, for tests.
    pub fn placements_len(&self) -> usize {
        self.lock().map(|s| s.placements.len()).unwrap_or(0)
    }

    /// Server mint buckets held, for tests.
    pub fn server_buckets(&self) -> usize {
        self.lock()
            .ok()
            .and_then(|s| s.sessions.as_ref().map(|(_, l)| l.server_buckets()))
            .unwrap_or(0)
    }

    /// Sets the mint limits, with fresh buckets (tests and dev runs).
    pub fn set_mint_limits(&self, mint: MintConfig) -> Result<(), StoreError> {
        let mut state = self.lock()?;
        let (_, limits) = state.sessions.as_mut().ok_or(StoreError::SessionsOff)?;
        *limits = MintLimits::new(mint);
        Ok(())
    }

    /// The key the server hosting `session` checks join tokens with. ONLN-05 hands it over at
    /// allocation; until then only tests and dev tools read it.
    #[cfg(feature = "tools")]
    pub fn session_join_key(
        &self,
        session: euc_online::SessionId,
    ) -> Result<euc_online::SessionJoinKey, StoreError> {
        let state = self.lock()?;
        let (host, _) = state.sessions.as_ref().ok_or(StoreError::SessionsOff)?;
        Ok(host.session_join_key(session))
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, State>, StoreError> {
        self.state.lock().map_err(|_| StoreError::Internal)
    }

    /// Live auth tokens, all accounts together.
    pub fn live_tokens(&self) -> usize {
        self.lock().map(|s| s.tokens.len()).unwrap_or(0)
    }
}

fn random<const N: usize>() -> Result<[u8; N], StoreError> {
    let mut bytes = [0u8; N];
    // Ids and keys are secret randomness by design; a service has no tick.
    #[allow(clippy::disallowed_methods)]
    getrandom::fill(&mut bytes).map_err(|_| StoreError::Internal)?;
    Ok(bytes)
}

fn token_hash(token: &[u8]) -> [u8; 32] {
    *blake3::hash(token).as_bytes()
}

impl State {
    fn profile(&self, account: AccountId) -> Result<PlayerProfile, StoreError> {
        let stored = self
            .accounts
            .get(&account)
            .ok_or(StoreError::Unauthenticated)?;
        Ok(PlayerProfile {
            account,
            name: display_name(stored),
            platforms: vec![PlatformLink {
                platform: stored.identity.platform.clone(),
                platform_account: stored.identity.platform_account.clone(),
            }],
            ratings: Vec::new(),
            sanctions: Vec::new(),
        })
    }

    /// Drops expired tokens.
    fn reap(&mut self, now_s: u64) {
        let expired: Vec<[u8; 32]> = self
            .tokens
            .iter()
            .filter(|(_, t)| t.expires_s <= now_s)
            .map(|(h, _)| *h)
            .collect();
        for hash in expired {
            if let Some(entry) = self.tokens.remove(&hash)
                && let Some(account) = self.accounts.get_mut(&entry.account)
            {
                account.tokens.retain(|h| *h != hash);
            }
        }
    }

    fn new_account(&mut self, identity: &PlatformIdentity) -> Result<AccountId, StoreError> {
        let account = loop {
            let id = AccountId(u128::from_le_bytes(random()?));
            if id.0 != 0 && !self.accounts.contains_key(&id) && !self.tombstones.contains_key(&id) {
                break id;
            }
        };
        let telemetry_id = loop {
            let id = u64::from_le_bytes(random()?);
            if id != 0 && !self.telemetry_ids.contains(&id) {
                break id;
            }
        };
        self.telemetry_ids.insert(telemetry_id);
        self.identities.insert(identity.clone(), account);
        self.accounts.insert(
            account,
            Account {
                identity: identity.clone(),
                telemetry_id,
                residency_region: self.residency_region.clone(),
                bytes: ProfileBytes::default(),
                tokens: VecDeque::new(),
            },
        );
        Ok(account)
    }
}

impl AccountStore for MemoryStore {
    fn login(&self, identity: &PlatformIdentity, now_s: u64) -> Result<Login, StoreError> {
        let mut state = self.lock()?;
        state.reap(now_s);
        let account = match state.identities.get(identity) {
            Some(account) => *account,
            None => state.new_account(identity)?,
        };
        let auth_token: [u8; AUTH_TOKEN_BYTES] = random()?;
        let hash = token_hash(&auth_token);
        state.tokens.insert(
            hash,
            TokenEntry {
                account,
                expires_s: now_s.saturating_add(AUTH_TOKEN_LIFE_S),
            },
        );
        let stored = state.accounts.get_mut(&account).expect("live account");
        stored.tokens.push_back(hash);
        let mut revoked = Vec::new();
        while stored.tokens.len() > MAX_TOKENS_PER_ACCOUNT {
            revoked.extend(stored.tokens.pop_front());
        }
        let telemetry_id = stored.telemetry_id;
        let residency_region = stored.residency_region.clone();
        for hash in revoked {
            state.tokens.remove(&hash);
        }
        Ok(Login {
            profile: state.profile(account)?,
            auth_token,
            telemetry_id,
            residency_region,
        })
    }

    fn authenticate(&self, token: &[u8], now_s: u64) -> Result<AccountId, StoreError> {
        if token.len() != AUTH_TOKEN_BYTES {
            return Err(StoreError::Unauthenticated);
        }
        let state = self.lock()?;
        let entry = state
            .tokens
            .get(&token_hash(token))
            .ok_or(StoreError::Unauthenticated)?;
        if entry.expires_s <= now_s || !state.accounts.contains_key(&entry.account) {
            return Err(StoreError::Unauthenticated);
        }
        Ok(entry.account)
    }

    fn profile(&self, account: AccountId) -> Result<PlayerProfile, StoreError> {
        self.lock()?.profile(account)
    }

    fn profile_bytes(&self, account: AccountId) -> Result<ProfileBytes, StoreError> {
        let state = self.lock()?;
        Ok(state
            .accounts
            .get(&account)
            .ok_or(StoreError::Unauthenticated)?
            .bytes
            .clone())
    }

    fn put_profile_bytes(
        &self,
        account: AccountId,
        data: Vec<u8>,
        expected_revision: u64,
        now_ms: u64,
    ) -> Result<ProfileBytes, StoreError> {
        if data.len() > PROFILE_BYTES_MAX {
            return Err(StoreError::TooLarge);
        }
        let mut state = self.lock()?;
        let stored = state
            .accounts
            .get_mut(&account)
            .ok_or(StoreError::Unauthenticated)?;
        if stored.bytes.revision != expected_revision {
            return Err(StoreError::StaleRevision);
        }
        stored.bytes = ProfileBytes {
            data,
            revision: expected_revision + 1,
            stamp_ms: now_ms,
        };
        Ok(ProfileBytes {
            data: Vec::new(),
            ..stored.bytes.clone()
        })
    }

    fn export(&self, account: AccountId, now_s: u64) -> Result<Export, StoreError> {
        let mut state = self.lock()?;
        let social = state.social.export(account, now_s);
        let session = state
            .social
            .session_export(account, now_s)
            .map(|s| SessionRecord::from(&s));
        let stored = state
            .accounts
            .get(&account)
            .ok_or(StoreError::Unauthenticated)?;
        Ok(Export {
            profile: state.profile(account)?,
            profile_bytes: stored.bytes.clone(),
            telemetry_id: stored.telemetry_id,
            social,
            residency_region: stored.residency_region.clone(),
            session,
        })
    }

    fn delete(&self, account: AccountId, now_s: u64) -> Result<(), StoreError> {
        let mut state = self.lock()?;
        let stored = state
            .accounts
            .remove(&account)
            .ok_or(StoreError::Unauthenticated)?;
        state.identities.remove(&stored.identity);
        state.telemetry_ids.remove(&stored.telemetry_id);
        for hash in &stored.tokens {
            state.tokens.remove(hash);
        }
        state.tombstones.insert(account, now_s);
        state.social.remove_account(account);
        state.settle();
        Ok(())
    }
}

impl SocialStore for MemoryStore {
    fn social(
        &self,
        caller: AccountId,
        op: &mut dyn FnMut(&mut Social, &dyn Directory),
    ) -> Result<(), StoreError> {
        let mut state = self.lock()?;
        if !state.accounts.contains_key(&caller) {
            return Err(StoreError::Unauthenticated);
        }
        let State {
            accounts, social, ..
        } = &mut *state;
        op(social, &Accounts(accounts));
        state.settle();
        Ok(())
    }

    fn sweep(&self, now_s: u64) -> Result<(), StoreError> {
        let mut state = self.lock()?;
        state.social.sweep(now_s);
        if let Some((_, limits)) = state.sessions.as_mut() {
            limits.sweep(now_s.saturating_mul(1000));
        }
        state.placements.sweep(now_s);
        state.settle();
        Ok(())
    }

    fn set_party_cap(&self, cap: u32) -> Result<(), StoreError> {
        self.lock()?.social.set_cap(cap);
        Ok(())
    }

    fn sessions(
        &self,
        caller: AccountId,
        op: &mut dyn FnMut(&mut Social, &SessionHost, &mut MintLimits),
    ) -> Result<(), StoreError> {
        let mut state = self.lock()?;
        if !state.accounts.contains_key(&caller) {
            return Err(StoreError::Unauthenticated);
        }
        let State {
            social, sessions, ..
        } = &mut *state;
        let (host, limits) = sessions.as_mut().ok_or(StoreError::SessionsOff)?;
        op(social, host, limits);
        state.settle();
        Ok(())
    }

    fn placements(
        &self,
        caller: AccountId,
        op: &mut dyn FnMut(&mut Social, &SessionHost, &mut MintLimits, &mut Placements),
    ) -> Result<(), StoreError> {
        let mut state = self.lock()?;
        if !state.accounts.contains_key(&caller) {
            return Err(StoreError::Unauthenticated);
        }
        let State {
            social,
            sessions,
            placements,
            ..
        } = &mut *state;
        let (host, limits) = sessions.as_mut().ok_or(StoreError::SessionsOff)?;
        op(social, host, limits, placements);
        state.settle();
        Ok(())
    }

    fn finish_allocation(
        &self,
        session: SessionId,
        ticket: u64,
        server: Option<FleetServer>,
    ) -> Result<Option<FleetServer>, StoreError> {
        let mut state = self.lock()?;
        let live = state.social.session_live(session);
        Ok(state.placements.finish(session, ticket, server, live))
    }

    fn take_released(&self) -> Vec<FleetServer> {
        self.lock()
            .map(|mut s| s.placements.take_released())
            .unwrap_or_default()
    }

    fn fleet(&self) -> Option<Arc<dyn Fleet>> {
        self.lock().ok().and_then(|s| s.fleet.clone())
    }

    fn fleet_config(&self) -> FleetConfig {
        self.lock().map(|s| s.fleet_config).unwrap_or_default()
    }
}

/// The live accounts, as the social rules see them.
struct Accounts<'a>(&'a BTreeMap<AccountId, Account>);

impl Directory for Accounts<'_> {
    fn exists(&self, account: AccountId) -> bool {
        self.0.contains_key(&account)
    }

    /// The profile's name, from [`display_name`], the one source for names shown to other
    /// players, so a platform account id never reaches a party member (#303 review, R2).
    fn name(&self, account: AccountId) -> String {
        self.0.get(&account).map(display_name).unwrap_or_default()
    }
}

/// The name an account shows: its profile's `name`, and in parties and invites. For P3b's dev
/// platform that is the dev name; a platform bridge sets the platform's display name here,
/// never a platform account id.
fn display_name(account: &Account) -> String {
    account.identity.platform_account.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(name: &str) -> PlatformIdentity {
        PlatformIdentity {
            platform: "dev".into(),
            platform_account: name.into(),
        }
    }

    #[test]
    fn tokens_expire_are_capped_and_stored_hashed() {
        let store = MemoryStore::new();
        let first = store.login(&dev("a"), 100).unwrap();
        let account = first.profile.account;
        assert_eq!(store.authenticate(&first.auth_token, 100), Ok(account));
        assert_eq!(
            store.authenticate(&first.auth_token, 100 + AUTH_TOKEN_LIFE_S),
            Err(StoreError::Unauthenticated)
        );
        // The store holds the hash, never the token.
        {
            let state = store.state.lock().unwrap();
            assert!(!state.tokens.contains_key(&first.auth_token));
            assert!(state.tokens.contains_key(&token_hash(&first.auth_token)));
        }
        // Past the cap the oldest token is revoked.
        let logins: Vec<Login> = (0..MAX_TOKENS_PER_ACCOUNT)
            .map(|_| store.login(&dev("a"), 200).unwrap())
            .collect();
        assert_eq!(store.live_tokens(), MAX_TOKENS_PER_ACCOUNT);
        assert!(store.authenticate(&logins[0].auth_token, 200).is_ok());
        store.login(&dev("a"), 200).unwrap();
        assert_eq!(
            store.authenticate(&logins[0].auth_token, 200),
            Err(StoreError::Unauthenticated)
        );
        // A login reaps every expired token.
        store.login(&dev("b"), 200 + AUTH_TOKEN_LIFE_S).unwrap();
        assert_eq!(store.live_tokens(), 1);
    }

    #[test]
    fn an_account_keeps_the_region_it_was_made_with() {
        let a = MemoryStore::new().with_residency_region("test-a").unwrap();
        let b = MemoryStore::new().with_residency_region("test-b").unwrap();
        let la = a.login(&dev("p"), 0).unwrap();
        let lb = b.login(&dev("p"), 0).unwrap();
        assert_eq!(
            (la.residency_region.as_str(), lb.residency_region.as_str()),
            ("test-a", "test-b")
        );
        a.set_residency_region("test-c").unwrap();
        assert_eq!(a.login(&dev("p"), 1).unwrap().residency_region, "test-a");
        assert_eq!(a.login(&dev("q"), 1).unwrap().residency_region, "test-c");
        let account = la.profile.account;
        assert_eq!(a.export(account, 1).unwrap().residency_region, "test-a");
        a.delete(account, 2).unwrap();
        assert_eq!(a.login(&dev("p"), 3).unwrap().residency_region, "test-c");
    }

    #[test]
    fn an_invalid_residency_region_is_refused() {
        for bad in ["EU", "eu west", "-eu", "0123456789abcdefg"] {
            assert_eq!(
                MemoryStore::new().with_residency_region(bad).err(),
                Some(BadRegion(bad.into()))
            );
            assert!(MemoryStore::new().set_residency_region(bad).is_err());
            assert!(crate::residency_region_arg(bad)
                .unwrap_err()
                .starts_with("--residency-region"));
        }
        assert!(MemoryStore::new().with_residency_region("").is_ok());
        assert_eq!(crate::residency_region_arg("eu-1").unwrap(), "eu-1");
        assert_eq!(crate::residency_region_arg("").unwrap(), "");
    }

    #[test]
    fn telemetry_id_is_never_zero_and_unique() {
        let store = MemoryStore::new();
        let mut seen = BTreeSet::new();
        for i in 0..2000 {
            let login = store.login(&dev(&format!("p{i}")), 1).unwrap();
            assert_ne!(login.telemetry_id, 0);
            assert!(seen.insert(login.telemetry_id));
            assert_ne!(login.profile.account.0, 0);
        }
        // The same identity keeps its id.
        let again = store.login(&dev("p7"), 1).unwrap();
        assert!(seen.contains(&again.telemetry_id));
        assert_eq!(seen.len(), 2000);
    }

    #[test]
    fn put_after_delete_is_refused_and_nothing_comes_back() {
        let store = MemoryStore::new();
        let login = store.login(&dev("gone"), 1).unwrap();
        let account = login.profile.account;
        store
            .put_profile_bytes(account, b"x".to_vec(), 0, 1000)
            .unwrap();
        store.delete(account, 2).unwrap();
        assert_eq!(
            store.put_profile_bytes(account, b"y".to_vec(), 1, 3000),
            Err(StoreError::Unauthenticated)
        );
        assert_eq!(
            store.authenticate(&login.auth_token, 2),
            Err(StoreError::Unauthenticated)
        );
        assert!(store.profile(account).is_err());
        assert_eq!(store.live_tokens(), 0);
        let fresh = store.login(&dev("gone"), 3).unwrap();
        assert_ne!(fresh.profile.account, account);
        assert_ne!(fresh.telemetry_id, login.telemetry_id);
        let state = store.state.lock().unwrap();
        assert_eq!(state.tombstones.get(&account), Some(&2));
    }

    #[test]
    fn concurrent_first_logins_make_one_account() {
        let store = std::sync::Arc::new(MemoryStore::new());
        let accounts: Vec<AccountId> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let store = store.clone();
                    scope.spawn(move || store.login(&dev("race"), 1).unwrap().profile.account)
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(accounts.iter().all(|a| *a == accounts[0]));
    }

    // ---- social (ONLN-03) ---------------------------------------------------------------

    use euc_online::social::{SocialError, INVITE_LIFE_S, PARTY_IDLE_S};
    use euc_online::PartyId;

    /// Runs one social rule for `caller`.
    fn with<R>(
        store: &MemoryStore,
        caller: AccountId,
        f: impl FnOnce(&mut Social, &dyn Directory) -> R,
    ) -> Result<R, StoreError> {
        let mut f = Some(f);
        let mut out = None;
        store.social(caller, &mut |s, d| out = f.take().map(|f| f(s, d)))?;
        Ok(out.expect("ran"))
    }

    fn account(store: &MemoryStore, name: &str) -> AccountId {
        store.login(&dev(name), 1).unwrap().profile.account
    }

    #[test]
    fn concurrent_accepts_respect_the_cap() {
        let store = std::sync::Arc::new(MemoryStore::with_party_cap(3));
        let lead = account(&store, "lead");
        let party = PartyId(77);
        with(&store, lead, |s, _| s.create_party(lead, party, 1))
            .unwrap()
            .unwrap();
        let joiners: Vec<AccountId> = (0..8).map(|i| account(&store, &format!("j{i}"))).collect();
        for j in &joiners {
            with(&store, lead, |s, d| s.invite(lead, *j, d.exists(*j), 1))
                .unwrap()
                .unwrap();
        }
        // The bucket allows ten at once; eight went.
        let joined: Vec<bool> = std::thread::scope(|scope| {
            let handles: Vec<_> = joiners
                .iter()
                .map(|j| {
                    let store = store.clone();
                    let j = *j;
                    scope.spawn(move || {
                        with(&store, j, |s, _| s.accept(j, party, 2))
                            .unwrap()
                            .is_ok()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(joined.iter().filter(|j| **j).count(), 2);
        let members = with(&store, lead, |s, _| s.party(lead, 2))
            .unwrap()
            .unwrap();
        assert_eq!(members.members.len(), 3);
    }

    #[test]
    fn social_writes_after_delete_are_unauthenticated() {
        let store = MemoryStore::new();
        let a = account(&store, "a");
        let b = account(&store, "b");
        with(&store, a, |s, _| s.create_party(a, PartyId(1), 1))
            .unwrap()
            .unwrap();
        with(&store, a, |s, d| s.invite(a, b, d.exists(b), 1))
            .unwrap()
            .unwrap();
        with(&store, a, |s, _| s.block(a, AccountId(99), 1))
            .unwrap()
            .unwrap();
        store.delete(a, 2).unwrap();
        // Admitted before the deletion, run after it: nothing is written.
        assert_eq!(
            with(&store, a, |s, _| s.create_party(a, PartyId(2), 2)).unwrap_err(),
            StoreError::Unauthenticated
        );
        assert_eq!(
            with(&store, a, |s, _| s.block(a, b, 2)).unwrap_err(),
            StoreError::Unauthenticated
        );
        // The deletion cascaded in the same critical section: b's invite is gone.
        assert!(with(&store, b, |s, _| s.invites(b, 2)).unwrap().is_empty());
        assert_eq!(
            with(&store, b, |s, _| s.accept(b, PartyId(1), 2)).unwrap(),
            Err(SocialError::InviteInvalid)
        );
        let social = with(&store, b, |s, _| s.export(a, 2)).unwrap();
        assert!(social.blocked.is_empty() && social.party.is_none());
    }

    fn with_sessions(store: MemoryStore) -> MemoryStore {
        use euc_online::join::{JoinKey, JOIN_KEY_ID};
        store.with_sessions(
            SessionHost::new(
                7,
                euc_transport::Key::derive("store test", b"token"),
                JoinKey::from_bytes(JOIN_KEY_ID, [3; 32]),
                std::net::SocketAddr::from(([127, 0, 0, 1], 40_000)),
                euc_online::RegionId("local".into()),
                30,
                10,
            ),
            MintConfig::default(),
        )
    }

    /// A join, as the `Sessions` service runs it: check, mint and record in one locked step.
    fn join(store: &MemoryStore, caller: AccountId, id: euc_online::SessionId) -> bool {
        let mut ok = false;
        store
            .sessions(caller, &mut |s, host, limits| {
                ok = s.joinable_session(caller, id, 1).is_ok()
                    && limits
                        .mint(
                            host,
                            caller,
                            id,
                            euc_transport::ClientId(caller.0 as u64),
                            1000,
                        )
                        .is_ok();
                if ok {
                    s.add_player(caller, id);
                }
            })
            .unwrap();
        ok
    }

    #[test]
    fn ending_and_joining_are_atomic() {
        let store = std::sync::Arc::new(with_sessions(MemoryStore::with_party_cap(16)));
        let lead = account(&store, "lead");
        let party = PartyId(5);
        with(&store, lead, |s, _| s.create_party(lead, party, 1))
            .unwrap()
            .unwrap();
        let members: Vec<AccountId> = (0..15).map(|i| account(&store, &format!("m{i}"))).collect();
        for m in &members {
            with(&store, lead, |s, d| s.invite(lead, *m, d.exists(*m), 1))
                .unwrap()
                .ok();
            with(&store, *m, |s, _| s.accept(*m, party, 1))
                .unwrap()
                .ok();
        }
        let joined = with(&store, lead, |s, _| s.party(lead, 1))
            .unwrap()
            .unwrap();
        let members: Vec<AccountId> = joined
            .members
            .iter()
            .map(|m| m.account)
            .filter(|a| *a != lead)
            .collect();
        assert!(members.len() >= 8, "{}", members.len());
        let mut id = None;
        store
            .sessions(lead, &mut |s, host, _| {
                id = s
                    .create_private_session(
                        lead,
                        euc_online::SessionId(42),
                        euc_online::ModeId(1),
                        host.region.clone(),
                        1,
                    )
                    .ok()
                    .map(|x| x.id);
            })
            .unwrap();
        let id = id.unwrap();
        // Joins race the end: each either completed before it, and is in the ended session's
        // players, or comes after it, and is refused.
        let (results, ended) = std::thread::scope(|scope| {
            let joins: Vec<_> = members
                .iter()
                .map(|m| {
                    let store = store.clone();
                    let m = *m;
                    scope.spawn(move || (m, join(&store, m, id)))
                })
                .collect();
            let ender = {
                let store = store.clone();
                scope.spawn(move || {
                    let mut ended = None;
                    store
                        .sessions(lead, &mut |s, _, _| ended = s.end_session(lead, 1).unwrap())
                        .unwrap();
                    ended.unwrap()
                })
            };
            let results: Vec<(AccountId, bool)> =
                joins.into_iter().map(|h| h.join().unwrap()).collect();
            (results, ender.join().unwrap())
        });
        let ok: BTreeSet<AccountId> = results
            .iter()
            .filter(|(_, ok)| *ok)
            .map(|(m, _)| *m)
            .collect();
        let players: BTreeSet<AccountId> = ended.players.iter().copied().collect();
        assert_eq!(ok, players);
        // After the end, every join is refused.
        for m in &members {
            assert!(!join(&store, *m, id));
        }
    }

    #[test]
    fn the_sweep_deletes_what_reads_already_ignore() {
        let store = MemoryStore::new();
        let a = account(&store, "a");
        let b = account(&store, "b");
        with(&store, a, |s, _| s.create_party(a, PartyId(1), 1))
            .unwrap()
            .unwrap();
        with(&store, a, |s, d| s.invite(a, b, d.exists(b), 1))
            .unwrap()
            .unwrap();
        let held = |store: &MemoryStore| with(store, a, |s, _| s.held()).unwrap();
        assert_eq!(held(&store), [1, 1, 1, 0, 1]);
        let later = 1 + INVITE_LIFE_S.max(PARTY_IDLE_S);
        assert!(with(&store, b, |s, _| s.invites(b, later))
            .unwrap()
            .is_empty());
        store.sweep(later).unwrap();
        assert_eq!(held(&store), [0, 0, 0, 0, 0]);
    }
}
