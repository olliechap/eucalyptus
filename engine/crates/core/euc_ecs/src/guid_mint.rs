//! Guid derivation and runtime minting (ECS-18).
//!
//! Three namespaces share `EntityGuid`'s 64 bits. Authored guids (tools, from OS entropy) and
//! derived guids ([`EntityGuid::derive`], for prefab and level instances) keep bit 63 clear.
//! Runtime guids ([`GuidMinter`], for persistent things spawned in play) set it. So the
//! namespaces never collide, and the world itself never mints.

use serde::{Deserialize, Serialize};

use crate::{EcsError, EntityGuid, Resource};

impl EntityGuid {
    /// Set on every runtime (minted) guid and on no authored or derived one.
    pub const RUNTIME_BIT: u64 = 1 << 63;

    /// The BLAKE3 `derive_key` context of [`Self::derive`] v1. Public, not a secret, and it
    /// never changes.
    pub const DERIVE_V1_CONTEXT: &'static str = "eucalyptus 2026 euc_ecs EntityGuid::derive v1";

    /// Whether this guid was minted at run time ([`GuidMinter`]).
    pub const fn is_runtime(self) -> bool {
        self.0 & Self::RUNTIME_BIT != 0
    }

    /// An authored guid from raw bits, with bit 63 cleared so it can never sit in the runtime
    /// space; `None` for 0. Tools draw the bits from OS entropy and draw again on `None`.
    /// `euc_ecs` itself has no entropy source.
    pub fn authored_from_bits(bits: u64) -> Option<EntityGuid> {
        let bits = bits & !Self::RUNTIME_BIT;
        (bits != 0).then_some(EntityGuid(bits))
    }

    /// The guid of `local` inside the instance `instance`, the same on every platform.
    ///
    /// **v1, forever:** `blake3::derive_key(DERIVE_V1_CONTEXT, instance LE ‖ local LE)`, its
    /// first 8 bytes read as a little-endian `u64`, bit 63 cleared, and 0 mapped to 1. Total:
    /// any two guids hash, a runtime one included, and the result is always authored-space (bit
    /// 63 clear, never 0). Not commutative. Nest as `derive(derive(outer, inner_instance),
    /// local)`. This function is never edited: a `derive_v2` comes only with a format-version
    /// bump in every format that derives again at load.
    ///
    /// Not a security primitive: it is a domain-separated identifier hash with a public context,
    /// not a MAC, key or integrity check. Uniqueness is enforced by `DuplicateGuid` and the cook
    /// check, never by the hash.
    pub fn derive(instance: EntityGuid, local: EntityGuid) -> EntityGuid {
        let mut input = [0u8; 16];
        input[..8].copy_from_slice(&instance.0.to_le_bytes());
        input[8..].copy_from_slice(&local.0.to_le_bytes());
        let hash = blake3::derive_key(Self::DERIVE_V1_CONTEXT, &input);
        let mut head = [0u8; 8];
        head.copy_from_slice(&hash[..8]);
        EntityGuid(finish_derived(head))
    }
}

/// `derive`'s finishing step: little-endian `u64`, bit 63 cleared, 0 mapped to 1.
pub(crate) fn finish_derived(head: [u8; 8]) -> u64 {
    match u64::from_le_bytes(head) & !EntityGuid::RUNTIME_BIT {
        0 => 1,
        bits => bits,
    }
}

/// Mints runtime guids, `RUNTIME_BIT | minter_id << 40 | counter`, deterministically and never
/// twice. A resource of the authority (server, or the save's local authority); **clients never
/// mint**, they predict spawns without guids. The world never mints: give a guid with
/// `world.assign_guid(entity, minter.mint()?)`.
///
/// **Minter ids.** The engine assigns none; it only checks the range.
///
/// | Minter id | Owner |
/// |---|---|
/// | `0` | The local authority of a save lineage (single player, offline, a listen-server or co-op host). The save owns and persists it; its guids mean something only inside that lineage. Tests, headless runs, editor play and determinism runs use `0` in throwaway worlds. |
/// | `1..=2²³−1` | Online services: unique across the whole title, given to a durable owner (a persistent-world shard slot, a server-side tool), recorded before first use and never re-issued, even after the owner is retired or exhausted. |
///
/// **Crashes.** `from_state(state())` continues exactly where it stopped, so an owner must never
/// restore an older state than the guids it let escape. A save writes `state()` in the same
/// atomic save as the entities. A service keeps a reserved high-water mark: before minting at
/// or past its persisted mark it durably stores a state with `next` moved forward by a block,
/// and after a crash it resumes `from_state` at that mark, skipping the lost block for good.
///
/// **Rewinds.** Replay seeks and rollback on the authority may restore a `state()` taken beside
/// the snapshot only while no guid minted after it has reached persistence or another process.
///
/// **Exhaustion.** After `COUNTER_END` guids [`Self::mint`] refuses with
/// [`EcsError::GuidMinterExhausted`] and never wraps; the owner takes a new minter id and never
/// reuses the old one.
///
/// Not in world snapshots (resources are not snapshotted): its owner saves [`Self::state`].
#[derive(Debug)]
pub struct GuidMinter {
    minter_id: u32,
    next: u64,
}

impl Resource for GuidMinter {}

/// A [`GuidMinter`]'s persisted state: its minter id and the next counter value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuidMinterState {
    pub minter_id: u32,
    pub next: u64,
}

impl GuidMinter {
    /// The largest minter id: 23 bits.
    pub const MAX_MINTER_ID: u32 = (1 << 23) - 1;
    /// One past the last counter value: 40 bits.
    pub const COUNTER_END: u64 = 1 << 40;

    /// A minter starting at counter 0. Refuses an id above [`Self::MAX_MINTER_ID`] with
    /// [`EcsError::InvalidGuidMinter`].
    pub fn new(minter_id: u32) -> Result<Self, EcsError> {
        Self::from_state(GuidMinterState { minter_id, next: 0 })
    }

    /// The next runtime guid. At [`Self::COUNTER_END`] it refuses with
    /// [`EcsError::GuidMinterExhausted`] and changes nothing.
    pub fn mint(&mut self) -> Result<EntityGuid, EcsError> {
        if self.next >= Self::COUNTER_END {
            return Err(EcsError::GuidMinterExhausted {
                minter_id: self.minter_id,
            });
        }
        let guid = EntityGuid::RUNTIME_BIT | (u64::from(self.minter_id) << 40) | self.next;
        self.next += 1;
        Ok(EntityGuid(guid))
    }

    pub fn minter_id(&self) -> u32 {
        self.minter_id
    }

    /// What its owner persists.
    pub fn state(&self) -> GuidMinterState {
        GuidMinterState {
            minter_id: self.minter_id,
            next: self.next,
        }
    }

    /// Resumes from a persisted state. Any `next` in `0..=COUNTER_END` is accepted, so a service
    /// can resume at a reserved mark; an id above [`Self::MAX_MINTER_ID`] or a `next` past
    /// [`Self::COUNTER_END`] is refused with [`EcsError::InvalidGuidMinter`].
    pub fn from_state(state: GuidMinterState) -> Result<Self, EcsError> {
        if state.minter_id > Self::MAX_MINTER_ID || state.next > Self::COUNTER_END {
            return Err(EcsError::InvalidGuidMinter {
                minter_id: state.minter_id,
                next: state.next,
            });
        }
        Ok(Self {
            minter_id: state.minter_id,
            next: state.next,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finishing_maps_zero_and_the_runtime_bit_alone_to_one() {
        assert_eq!(finish_derived([0; 8]), 1);
        assert_eq!(finish_derived(0x8000_0000_0000_0000u64.to_le_bytes()), 1);
        assert_eq!(finish_derived(0x8000_0000_0000_0002u64.to_le_bytes()), 2);
    }
}
