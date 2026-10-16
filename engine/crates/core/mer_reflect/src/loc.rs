//! Localisation keys. The key lives here so any crate can store one without a UI edge;
//! `mer_ui` owns the string tables and lookup.

use serde::{Deserialize, Serialize};

/// A stable localisation key: the 64-bit FNV-1a hash of a namespaced id such as
/// `"hud.ammo.count"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LocKey(pub u64);

impl LocKey {
    /// Hashes `id`. Usable in `const` items.
    pub const fn from_id(id: &str) -> LocKey {
        let bytes = id.as_bytes();
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut i = 0;
        while i < bytes.len() {
            hash ^= bytes[i] as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            i += 1;
        }
        LocKey(hash)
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
        assert_eq!(LocKey::from_id("").0, 0xcbf2_9ce4_8422_2325);
        assert_eq!(LocKey::from_id("a").0, 0xaf63_dc4c_8601_ec8c);
    }
}
