//! The used-token cache (TRAN-13): the token ids a server has accepted, remembered until each
//! token expires. It refuses new ids when full and never evicts an unexpired one.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;

/// Used token ids a server remembers until each token expires (TRAN-13). When it is full of
/// unexpired ids, new connections are refused with `ServerFull`; an unexpired id is never
/// evicted, since a token readmitted would open a second connection under the same packet keys
/// with sequences from 0. Legitimate traffic fills it only above 65,536 / `net.token_expiry_s`
/// new connections a second (2,185/s at 30 s, 218/s at the 300 s maximum); the handshake
/// limiter allows about 2,560/s across all buckets. At most about 6.3 MiB.
pub(crate) const USED_TOKENS: usize = 65_536;

/// Token ids by id, with an expiry-ordered index for the prune. Both are `BTree`s, so nothing
/// depends on a random hasher.
pub(crate) struct UsedTokens {
    by_id: BTreeMap<u64, (u64, SocketAddr)>,
    by_expiry: BTreeSet<(u64, u64)>,
    cap: usize,
}

impl UsedTokens {
    pub(crate) fn new() -> Self {
        Self::with_cap(USED_TOKENS)
    }

    /// A smaller cap, for tests only.
    #[cfg(test)]
    pub(crate) fn with_test_cap(cap: usize) -> Self {
        Self::with_cap(cap)
    }

    fn with_cap(cap: usize) -> Self {
        Self {
            by_id: BTreeMap::new(),
            by_expiry: BTreeSet::new(),
            cap,
        }
    }

    /// Forgets every id whose token has expired: `expires <= now_s`, the second at which the
    /// handshake stops accepting the token.
    pub(crate) fn prune(&mut self, now_s: u64) {
        while let Some(&(expires, id)) = self.by_expiry.first() {
            if expires > now_s {
                break;
            }
            self.by_expiry.pop_first();
            self.by_id.remove(&id);
        }
    }

    /// The address that used `id`, if it is remembered.
    pub(crate) fn used_from(&self, id: u64) -> Option<SocketAddr> {
        self.by_id.get(&id).map(|&(_, from)| from)
    }

    pub(crate) fn is_full(&self) -> bool {
        self.by_id.len() >= self.cap
    }

    /// Remembers `id` until `expires`. Refuses, changing nothing, when full or when `id` is
    /// already remembered; never evicts.
    pub(crate) fn insert(&mut self, id: u64, expires: u64, from: SocketAddr) -> bool {
        if self.is_full() || self.by_id.contains_key(&id) {
            return false;
        }
        self.by_id.insert(id, (expires, from));
        self.by_expiry.insert((expires, id));
        true
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.by_id.len()
    }

    #[cfg(test)]
    pub(crate) fn cap(&self) -> usize {
        self.cap
    }

    #[cfg(test)]
    pub(crate) fn ids(&self) -> Vec<u64> {
        self.by_expiry.iter().map(|&(_, id)| id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    #[test]
    fn used_tokens_prune_in_expiry_order() {
        let mut t = UsedTokens::with_test_cap(4);
        assert!(t.insert(9, 20, addr(1)));
        assert!(t.insert(3, 10, addr(2)));
        assert!(t.insert(7, 10, addr(3)));
        assert!(t.insert(1, 30, addr(4)));
        // Ties on expiry are broken by id.
        assert_eq!(t.ids(), vec![3, 7, 9, 1]);
        // Full: refused, nothing changes.
        assert!(t.is_full());
        assert!(!t.insert(5, 5, addr(5)));
        assert_eq!(t.ids(), vec![3, 7, 9, 1]);
        assert_eq!(t.used_from(5), None);
        // A prune removes exactly the entries with `expires <= now_s`.
        t.prune(9);
        assert_eq!(t.len(), 4);
        t.prune(10);
        assert_eq!(t.ids(), vec![9, 1]);
        assert_eq!(t.used_from(3), None);
        assert_eq!(t.used_from(9), Some(addr(1)));
        assert!(!t.is_full());
        // A remembered id is never inserted twice.
        assert!(!t.insert(9, 40, addr(6)));
        assert_eq!(t.used_from(9), Some(addr(1)));
        t.prune(u64::MAX);
        assert_eq!(t.len(), 0);
    }
}
