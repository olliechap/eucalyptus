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
    /// `VoxelResync`s the validator passed.
    pub resyncs: u64,
    /// Resyncs honoured: the region was synced for the sender and not its catch-up in flight,
    /// so it was unsynced and a catch-up follows (V3).
    pub resyncs_honoured: u64,
    /// Resyncs ignored: the region was not synced for the sender, or is its catch-up in flight.
    /// Never a refusal.
    pub resyncs_ignored: u64,
    /// Catch-ups started (each encoded once, V15), completed (every page queued), abandoned
    /// (the region left the client's reach, or replication refused a page) and abandoned on a
    /// stall ([`crate::CATCHUP_STALL_SECONDS`]).
    pub catchups_started: u64,
    pub catchups_completed: u64,
    pub catchups_abandoned: u64,
    pub catchups_stalled: u64,
    /// Catch-ups abandoned because a batch for their region went while the client's queue was
    /// full, so its buffer may lack it (#878 review C1); the region stays unsynced and a fresh
    /// catch-up follows.
    pub catchups_unsynced_on_full_queue: u64,
    /// Catch-ups abandoned as too slow while a start waited on the cap
    /// ([`crate::CATCHUP_SLOW_FACTOR`], #878 review C2).
    pub catchups_slow: u64,
    /// Catch-up pages queued, and their message bytes.
    pub pages_sent: u64,
    pub page_bytes: u64,
    /// The most catch-up bytes held at once, charged by each region's bound (G1).
    pub peak_catchup_bytes: u64,
    /// Regions unsynced for a client whose queue was full at the flush after their batch went,
    /// since replication may have dropped it (G3).
    pub unsynced_on_full_queue: u64,
    /// Warnings that the clamped edit and catch-up rates can overflow a client's catch-up
    /// buffer for the largest region (VOX-14): at most one.
    pub catchup_buffer_warnings: u64,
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
    /// Batches for a region that is `Unsynced` with no assembly, has no proxy, or is of no
    /// followed field.
    pub dropped: u64,
    /// Batches held for the region being assembled, and times that buffer passed
    /// [`crate::MAX_ASSEMBLY_BUFFER_BYTES`] and was cleared.
    pub buffered: u64,
    pub buffer_overflows: u64,
    /// Pages refused under V12 and the order rule (G2): too many pages, a page past `pages`, a
    /// changed `pages`, a page out of order, or bytes that do not decode. Each ends in a resync
    /// when its run ends.
    pub pages_refused: u64,
    /// Pages dropped with no resync: for a region with no proxy, at or below a `Synced` region's
    /// seq (R8), or a page other than 0 with no assembly open.
    pub pages_dropped: u64,
    /// Catch-ups loaded; assemblies started afresh by a page 0 of the same key, and replaced by
    /// a page 0 of another (G2).
    pub catchups_loaded: u64,
    pub assembly_restarted: u64,
    pub assembly_replaced: u64,
    /// `VoxelResync`s sent, and of those the ones sent again because the region was still
    /// `Unsynced` [`crate::RESYNC_RETRY_SECONDS`] after the last (#878 review C3).
    pub resyncs_sent: u64,
    pub resyncs_retried: u64,
    /// Fields refused as different from the server's.
    pub mismatched: u64,
    /// Regions a replay seek's keyframe seeded and the follow loaded (REPL-41); seeded regions
    /// whose pages were incomplete or did not decode, left `Unsynced` at their base; and seeds
    /// dropped: for a region with no proxy after the seek, not `Unsynced` after its reset, or
    /// of a field not followed.
    pub seeds_loaded: u64,
    pub seeds_refused: u64,
    pub seeds_dropped: u64,
}
