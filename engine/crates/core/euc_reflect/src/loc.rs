//! Localisation keys. The key lives here so any crate can store one without a UI edge;
//! `euc_ui` owns the string tables and lookup.
//!
//! # The hash (REFL-06)
//!
//! `LocKey::from_id(id)` is 64-bit FNV-1a over the UTF-8 bytes of `id`, exactly as given:
//!
//! - offset basis (the seed): `0xcbf29ce484222325` ([`LocKey::OFFSET_BASIS`]);
//! - prime: `0x100000001b3` ([`LocKey::PRIME`]);
//! - for each byte: `hash ^= byte; hash = hash.wrapping_mul(PRIME)`;
//! - width: 64 bits, the whole state, untruncated;
//! - no length prefix or terminator, no case folding, no Unicode normalisation, and no per-build
//!   or per-process seed.
//!
//! The result is the same on every target, endianness and build profile, and in `const` items.
//! A key is stored as that `u64`: little-endian in the binary codec. Saves and cooked tables hold
//! these numbers, so changing any part of the hash changes saved bytes and needs a key-format
//! version and a migration. Two ids that hash to one key are fixed by renaming one of them, never
//! by changing the hash. [`LocKeySet`] finds such pairs; the build runs it over every id the
//! engine names (`xtask loc-keys`).
//!
//! # Text formats (REFL-20)
//!
//! A key has no id inside it, so a text writer finds the id through a reverse table: a
//! [`LocKeySet`] of every known id (what `xtask loc-keys` builds), installed for the write with
//! [`with_loc_ids`]. In a human-readable format (RON, JSON) a key the table holds is written as
//! its id string, `"menu.play"`; a key it does not hold, or any key written with no table
//! installed, is written as its number, as before REFL-20. Reading takes either form: a string is
//! hashed with [`LocKey::from_id`], a number is the key. Non-human-readable serde formats always
//! write and read the bare `u64`, so no binary bytes change.
//!
//! The same table is the migration path for a future key-format change: [`LocKeySet::carry_over`]
//! maps an old key to its id and rehashes it with the new format. A key whose id is not in the
//! table cannot be carried over, because the hash cannot be undone.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A stable localisation key: the 64-bit FNV-1a hash of a namespaced id such as
/// `"hud.ammo.count"`. See the module docs for the exact contract.
///
/// Serde writes it as its id string in text formats when a reverse table is installed and holds
/// the id ([`with_loc_ids`]), and as its `u64` otherwise; see the module docs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocKey(pub u64);

thread_local! {
    /// The reverse table [`with_loc_ids`] installed on this thread, if any.
    static LOC_IDS: RefCell<Option<Arc<LocKeySet>>> = const { RefCell::new(None) };
}

/// Restores the table that was installed before a [`with_loc_ids`] scope, on return or unwind.
struct LocIdsScope(Option<Arc<LocKeySet>>);

impl Drop for LocIdsScope {
    fn drop(&mut self) {
        let previous = self.0.take();
        LOC_IDS.with(|ids| *ids.borrow_mut() = previous);
    }
}

/// Runs `write` with `ids` as this thread's reverse table, so every [`LocKey`] serialised to a
/// human-readable format inside it is written as its id string where `ids` holds one. Scopes
/// nest; the table that was installed before comes back when `write` returns or unwinds.
pub fn with_loc_ids<R>(ids: &Arc<LocKeySet>, write: impl FnOnce() -> R) -> R {
    let previous = LOC_IDS.with(|slot| slot.borrow_mut().replace(Arc::clone(ids)));
    let _scope = LocIdsScope(previous);
    write()
}

impl Serialize for LocKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            let id = LOC_IDS.with(|ids| {
                ids.borrow()
                    .as_ref()
                    .and_then(|set| set.id_of(*self).map(str::to_owned))
            });
            if let Some(id) = id {
                return serializer.serialize_str(&id);
            }
        }
        serializer.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for LocKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KeyVisitor;

        impl Visitor<'_> for KeyVisitor {
            type Value = LocKey;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a localisation id string or a 64-bit key")
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<LocKey, E> {
                Ok(LocKey(v))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<LocKey, E> {
                u64::try_from(v)
                    .map(LocKey)
                    .map_err(|_| E::invalid_value(de::Unexpected::Signed(v), &self))
            }

            fn visit_u128<E: de::Error>(self, v: u128) -> Result<LocKey, E> {
                u64::try_from(v).map(LocKey).map_err(|_| {
                    E::invalid_value(de::Unexpected::Other("a number over 64 bits"), &self)
                })
            }

            fn visit_i128<E: de::Error>(self, v: i128) -> Result<LocKey, E> {
                u64::try_from(v).map(LocKey).map_err(|_| {
                    E::invalid_value(de::Unexpected::Other("a number outside 64 bits"), &self)
                })
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<LocKey, E> {
                Ok(LocKey::from_id(v))
            }
        }

        if deserializer.is_human_readable() {
            deserializer.deserialize_any(KeyVisitor)
        } else {
            deserializer.deserialize_u64(KeyVisitor)
        }
    }
}

impl LocKey {
    /// FNV-1a 64's offset basis: the hash of the empty id.
    pub const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    /// FNV-1a 64's prime.
    pub const PRIME: u64 = 0x0000_0100_0000_01b3;
    /// The longest id [`LocKey::check_id`] accepts, in bytes.
    pub const MAX_ID_LEN: usize = 128;

    /// Hashes `id`. Usable in `const` items.
    pub const fn from_id(id: &str) -> LocKey {
        let bytes = id.as_bytes();
        let mut hash = Self::OFFSET_BASIS;
        let mut i = 0;
        while i < bytes.len() {
            hash ^= bytes[i] as u64;
            hash = hash.wrapping_mul(Self::PRIME);
            i += 1;
        }
        LocKey(hash)
    }

    /// Checks `id` against the id grammar: one or more segments joined by `.`, each one or
    /// more of `a-z`, `0-9`, `_` and `-`, at most [`LocKey::MAX_ID_LEN`] bytes in all. The hash
    /// does not depend on it; the build holds the engine's own ids to it.
    pub fn check_id(id: &str) -> Result<(), LocIdError> {
        if id.is_empty() {
            return Err(LocIdError::Empty);
        }
        if id.len() > Self::MAX_ID_LEN {
            return Err(LocIdError::TooLong(id.len()));
        }
        for segment in id.split('.') {
            if segment.is_empty() {
                return Err(LocIdError::EmptySegment);
            }
            if let Some(c) = segment
                .chars()
                .find(|c| !matches!(c, 'a'..='z' | '0'..='9' | '_' | '-'))
            {
                return Err(LocIdError::BadChar(c));
            }
        }
        Ok(())
    }
}

impl fmt::Display for LocKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "loc:{:016x}", self.0)
    }
}

/// Why an id breaks the grammar of [`LocKey::check_id`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocIdError {
    Empty,
    /// Longer than [`LocKey::MAX_ID_LEN`] bytes; holds the length.
    TooLong(usize),
    /// Starts or ends with `.`, or has `..`.
    EmptySegment,
    /// A character outside `a-z`, `0-9`, `_`, `-` and `.`.
    BadChar(char),
}

impl fmt::Display for LocIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LocIdError::Empty => f.write_str("the id is empty"),
            LocIdError::TooLong(len) => write!(
                f,
                "the id is {len} bytes, over the limit of {}",
                LocKey::MAX_ID_LEN
            ),
            LocIdError::EmptySegment => f.write_str("the id has an empty segment"),
            LocIdError::BadChar(c) => write!(
                f,
                "the id has {c:?}; ids use a-z, 0-9, '_' and '-' in segments joined by '.'"
            ),
        }
    }
}

impl std::error::Error for LocIdError {}

/// One id and where it was seen (a `path:line`, a table's path, a setting).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocIdSite {
    pub id: String,
    pub origin: String,
}

impl fmt::Display for LocIdSite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} ({})", self.id, self.origin)
    }
}

/// Two different ids that hash to one key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocKeyCollision {
    pub key: LocKey,
    /// The id the set held first.
    pub first: LocIdSite,
    /// The id that collided with it.
    pub second: LocIdSite,
}

impl fmt::Display for LocKeyCollision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "loc key collision: {} and {} both hash to {}; rename one of them",
            self.first, self.second, self.key
        )
    }
}

impl std::error::Error for LocKeyCollision {}

/// Every id seen, by key, with where each was first seen. One key with two different ids is a
/// collision; the same id seen again is not.
#[derive(Clone, Debug, Default)]
pub struct LocKeySet {
    ids: BTreeMap<LocKey, LocIdSite>,
}

impl LocKeySet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `id`, seen at `origin`. A different id already under the same key is a collision;
    /// the set keeps the first.
    pub fn insert(&mut self, id: &str, origin: &str) -> Result<LocKey, LocKeyCollision> {
        let key = LocKey::from_id(id);
        if let Some(first) = self.ids.get(&key) {
            if first.id == id {
                return Ok(key);
            }
            return Err(LocKeyCollision {
                key,
                first: first.clone(),
                second: LocIdSite {
                    id: id.to_string(),
                    origin: origin.to_string(),
                },
            });
        }
        self.ids.insert(
            key,
            LocIdSite {
                id: id.to_string(),
                origin: origin.to_string(),
            },
        );
        Ok(key)
    }

    /// The id held under `key`.
    pub fn id_of(&self, key: LocKey) -> Option<&str> {
        self.ids.get(&key).map(|site| site.id.as_str())
    }

    /// Carries `old` over to a new key format: the id this set holds under `old`, rehashed with
    /// `rehash` (the new format's `from_id`). `None` when the set holds no id for `old`; such a
    /// key cannot be carried over, because the hash cannot be undone.
    pub fn carry_over(&self, old: LocKey, rehash: impl Fn(&str) -> LocKey) -> Option<LocKey> {
        self.id_of(old).map(rehash)
    }

    /// Every key with its id and first origin, in key order.
    pub fn iter(&self) -> impl Iterator<Item = (LocKey, &LocIdSite)> + '_ {
        self.ids.iter().map(|(key, site)| (*key, site))
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_hash_with_fnv1a_and_work_in_const_items() {
        const PLAY: LocKey = LocKey::from_id("menu.play");
        assert_eq!(PLAY, LocKey::from_id("menu.play"));
        assert_ne!(PLAY, LocKey::from_id("menu.quit"));
        // FNV-1a 64 of the empty string is the offset basis; of "a" it is a known value.
        assert_eq!(LocKey::from_id("").0, 0xcbf2_9ce4_8422_2325); // loc-ids: ignore
        assert_eq!(LocKey::from_id("a").0, 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn the_hash_is_fnv1a_64_with_the_documented_constants() {
        // Written out the long way, apart from `from_id`, for an id with a multi-byte char.
        let id = "hud.ammo.count.é";
        let mut hash = LocKey::OFFSET_BASIS;
        for byte in id.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(LocKey::PRIME);
        }
        assert_eq!(LocKey::from_id(id).0, hash);
        assert_eq!(LocKey::from_id("").0, LocKey::OFFSET_BASIS); // loc-ids: ignore
        assert_eq!(LocKey(0xab).to_string(), "loc:00000000000000ab");
    }

    #[test]
    fn ids_follow_the_grammar() {
        for good in [
            "menu",
            "menu.play",
            "setting.r.post.flash_limiter",
            "a-b.c_9",
        ] {
            assert_eq!(LocKey::check_id(good), Ok(()), "{good}");
        }
        assert_eq!(LocKey::check_id(""), Err(LocIdError::Empty));
        assert_eq!(
            LocKey::check_id("menu..play"),
            Err(LocIdError::EmptySegment)
        );
        assert_eq!(LocKey::check_id(".menu"), Err(LocIdError::EmptySegment));
        assert_eq!(LocKey::check_id("menu."), Err(LocIdError::EmptySegment));
        assert_eq!(LocKey::check_id("Menu.play"), Err(LocIdError::BadChar('M')));
        assert_eq!(LocKey::check_id("menu play"), Err(LocIdError::BadChar(' ')));
        let long = "a".repeat(LocKey::MAX_ID_LEN + 1);
        assert_eq!(
            LocKey::check_id(&long),
            Err(LocIdError::TooLong(LocKey::MAX_ID_LEN + 1))
        );
        assert_eq!(LocKey::check_id(&long[1..]), Ok(()));
    }

    #[test]
    fn the_same_id_twice_is_not_a_collision() {
        let mut set = LocKeySet::new();
        let key = set.insert("menu.play", "a.rs:1").unwrap();
        assert_eq!(set.insert("menu.play", "b.rs:2"), Ok(key));
        assert_eq!(set.len(), 1);
        assert_eq!(set.id_of(key), Some("menu.play"));
        let (_, site) = set.iter().next().unwrap();
        assert_eq!(site.origin, "a.rs:1", "the first origin is kept");
    }

    #[test]
    fn a_set_reports_both_ids_of_a_collision() {
        // A real FNV-1a 64 collision, found offline (see tests/loc_key_goldens.rs).
        let mut set = LocKeySet::new();
        set.insert("c.8d3411ac41b40c8c", "strings/menu.ron")
            .unwrap();
        let err = set
            .insert("c.521763bcf76ced5a", "src/hud.rs:7")
            .unwrap_err();
        assert_eq!(err.key, LocKey(0x9c08_94ac_7e86_d3f4));
        assert_eq!(err.first.id, "c.8d3411ac41b40c8c");
        assert_eq!(err.second.origin, "src/hud.rs:7");
        let text = err.to_string();
        assert!(
            text.contains("\"c.8d3411ac41b40c8c\" (strings/menu.ron)"),
            "{text}"
        );
        assert!(
            text.contains("\"c.521763bcf76ced5a\" (src/hud.rs:7)"),
            "{text}"
        );
        assert!(text.contains("loc:9c0894ac7e86d3f4"), "{text}");
        assert_eq!(
            set.id_of(err.key),
            Some("c.8d3411ac41b40c8c"),
            "the first is kept"
        );
    }
}
