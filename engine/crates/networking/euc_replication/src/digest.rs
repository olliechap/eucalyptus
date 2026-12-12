//! Snapshot digests (REPL-47, `tools` only): a hash of the whole replicated state a sampled
//! `SnapshotMsg` carries, computed by the server as it sends the message and by the client once
//! it has decoded it, so a test across processes can compare the state exactly, whatever the
//! timing (`reviews/ver34-scope-ruling.md`).
//!
//! The digest is FNV-1a 64 over, for each entity in the message's wire order (by baseline offset,
//! largest first, then by index): its `NetEntity` bits (4 bytes, little-endian), its exact flag
//! (1 byte), its component count (2 bytes), then each component in ascending net id: the id (2
//! bytes), the bit length (4 bytes) and the absolute encoded value at the message's tick (the bytes
//! a delta decodes to, never the delta). A component the snapshot removed is absent from the
//! entity's list, and the count and ids make that differ from one that is present.

use std::collections::VecDeque;

use euc_transport::ConnectionId;

use crate::ids::{ComponentNetId, NetEntity};

/// How many digests each side keeps (per connection on the server).
pub const DIGEST_RING: usize = 256;

/// Samples a snapshot digest for every `SnapshotMsg` built or received at a tick divisible by
/// `every_ticks` (0 is treated as 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DigestSampler {
    pub every_ticks: u64,
}

impl DigestSampler {
    pub(crate) fn due(&self, tick: u64) -> bool {
        tick.is_multiple_of(self.every_ticks.max(1))
    }
}

/// One sampled `SnapshotMsg`'s digest. A tick's snapshot may be split over several messages:
/// `piece` names the message by the first entity it lists (`NetEntity::to_bits`), which both
/// sides know without counting messages, so a lost or reordered message cannot shift the key; an
/// empty message is `u64::MAX`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapshotDigest {
    pub tick: u64,
    pub piece: u64,
    pub connection: ConnectionId,
    pub digest: u64,
    /// The entities hashed. On a client, an entity whose delta baseline was gone is not hashed,
    /// so a digest over fewer entities than the server's says so rather than hiding it.
    pub entities: u32,
}

/// FNV-1a 64 over a snapshot's entities.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fnv(u64);

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

impl Default for Fnv {
    fn default() -> Self {
        Self(FNV_OFFSET)
    }
}

impl Fnv {
    pub fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(FNV_PRIME);
        }
    }

    /// One entity: its id, exact flag and components, in ascending id order.
    pub fn entity<'a>(
        &mut self,
        net: NetEntity,
        exact: bool,
        count: usize,
        comps: impl Iterator<Item = (ComponentNetId, u32, &'a [u8])>,
    ) {
        self.bytes(&net.to_bits().to_le_bytes());
        self.bytes(&[u8::from(exact)]);
        self.bytes(&(count as u16).to_le_bytes());
        for (id, bits, bytes) in comps {
            self.bytes(&id.index().to_le_bytes());
            self.bytes(&bits.to_le_bytes());
            self.bytes(bytes);
        }
    }

    pub fn finish(self) -> u64 {
        self.0
    }
}

/// A ring of the last [`DIGEST_RING`] digests, allocated once.
#[derive(Debug)]
pub(crate) struct DigestRing(VecDeque<SnapshotDigest>);

impl DigestRing {
    pub fn new() -> Self {
        Self(VecDeque::with_capacity(DIGEST_RING))
    }

    pub fn push(&mut self, d: SnapshotDigest) {
        if self.0.len() == DIGEST_RING {
            self.0.pop_front();
        }
        self.0.push_back(d);
    }

    pub fn iter(&self) -> impl Iterator<Item = &SnapshotDigest> + '_ {
        self.0.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hash and its input layout, pinned: FNV-1a 64's own test vector, then one entity.
    #[test]
    fn the_digest_of_a_fixed_entity_is_pinned() {
        let mut h = Fnv::default();
        h.bytes(b"a");
        assert_eq!(h.finish(), 0xaf63_dc4c_8601_ec8c);
        let comps = [
            (ComponentNetId::new(0), 12u32, &[0x34u8, 0x02][..]),
            (ComponentNetId::new(3), 8u32, &[0x80u8][..]),
        ];
        let mut h = Fnv::default();
        h.entity(
            NetEntity::from_bits(0x0000_2a05),
            true,
            comps.len(),
            comps.into_iter(),
        );
        assert_eq!(h.finish(), 0x87dc_cd9f_dd4d_33ba, "{:#x}", h.finish());
    }
}
