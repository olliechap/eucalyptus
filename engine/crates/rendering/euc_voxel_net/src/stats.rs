//! What the server and a client have done, for tests, tools and a future anti-cheat signal.

use std::collections::BTreeMap;

use euc_transport::ConnectionId;

/// The server's counts. `rejected` holds the drain's refusals (`"busy"`, `"budget"`) per
/// connection, which go neither to `RpcRejections` nor to anti-cheat (V19); its rows go when
/// the connection does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoxelNetStats {
    /// Requests applied.
    pub accepted: u64,
    pub rejected: BTreeMap<(ConnectionId, &'static str), u64>,
    /// Batches multicast, and their message bytes (header included).
    pub batches_sent: u64,
    pub batch_bytes: u64,
    /// Batches replication refused for a reason other than a full queue, dropped.
    pub batches_dropped: u64,
    /// Times a group of batches waited because the multicast queue was full (R9).
    pub groups_waited: u64,
    /// `VoxelResync`s received and counted; VOX-08d honours none.
    pub resyncs: u64,
    /// Catch-up pages sent (VOX-08e); always 0 in VOX-08d.
    pub pages_sent: u64,
}

impl VoxelNetStats {
    /// The drain's refusals of `conn` for `reason`.
    pub fn rejected_for(&self, conn: ConnectionId, reason: &str) -> u64 {
        self.rejected
            .iter()
            .filter(|((c, r), _)| *c == conn && *r == reason)
            .map(|(_, n)| n)
            .sum()
    }

    /// Every drain refusal for `reason`.
    pub fn rejected_total(&self, reason: &str) -> u64 {
        self.rejected
            .iter()
            .filter(|((_, r), _)| *r == reason)
            .map(|(_, n)| n)
            .sum()
    }
}

/// A client's counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VoxelFollowStats {
    /// Batches applied.
    pub applied: u64,
    /// Batches at or below the region's seq, dropped.
    pub stale: u64,
    /// Batches past the region's seq plus one: the region went `Unsynced`.
    pub gaps: u64,
    /// Batches for a region that is `Unsynced`, has no proxy, or is of no followed field.
    pub dropped: u64,
    /// Catch-up pages dropped (every page in VOX-08d).
    pub pages_refused: u64,
    /// Fields refused as different from the server's.
    pub mismatched: u64,
}
