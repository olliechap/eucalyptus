//! The account store: accounts, the platform identities linked to them, profile bytes,
//! telemetry ids and auth tokens. [`MemoryStore`] holds it in memory for P3b; a database comes
//! with persistence (ONLN-09/10).
//!
//! Auth tokens are 32 random bytes that only the client holds: the store keeps each token's
//! BLAKE3 hash, so a dump of the store holds nothing a caller could send. Every operation on an
//! account runs under the store's one lock, so a write racing a deletion cannot bring data back.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Mutex;

use euc_online::{AccountId, PlatformLink, PlayerProfile, ProfileBytes, PROFILE_BYTES_MAX};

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
}

/// What a login returns.
#[derive(Clone, PartialEq)]
pub struct Login {
    pub profile: PlayerProfile,
    pub auth_token: [u8; AUTH_TOKEN_BYTES],
    pub telemetry_id: u64,
}

/// What an export returns.
#[derive(Clone, PartialEq)]
pub struct Export {
    pub profile: PlayerProfile,
    pub profile_bytes: ProfileBytes,
    pub telemetry_id: u64,
}

/// Where accounts live. Every call takes the time from the caller's clock.
pub trait AccountStore: Send + Sync + 'static {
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
    fn export(&self, account: AccountId) -> Result<Export, StoreError>;
    /// Deletes an account: profile, profile bytes, identity links and telemetry id go, and
    /// every auth token of it stops working. Only the id and the time of deletion stay.
    fn delete(&self, account: AccountId, now_s: u64) -> Result<(), StoreError>;
}

struct Account {
    identity: PlatformIdentity,
    telemetry_id: u64,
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
    /// Deleted accounts and when: the id is never issued again.
    tombstones: BTreeMap<AccountId, u64>,
    telemetry_ids: BTreeSet<u64>,
    tokens: BTreeMap<[u8; 32], TokenEntry>,
}

/// The store in memory.
#[derive(Default)]
pub struct MemoryStore {
    state: Mutex<State>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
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
            name: stored.identity.platform_account.clone(),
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
        for hash in revoked {
            state.tokens.remove(&hash);
        }
        Ok(Login {
            profile: state.profile(account)?,
            auth_token,
            telemetry_id,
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

    fn export(&self, account: AccountId) -> Result<Export, StoreError> {
        let state = self.lock()?;
        let stored = state
            .accounts
            .get(&account)
            .ok_or(StoreError::Unauthenticated)?;
        Ok(Export {
            profile: state.profile(account)?,
            profile_bytes: stored.bytes.clone(),
            telemetry_id: stored.telemetry_id,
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
        Ok(())
    }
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
}
