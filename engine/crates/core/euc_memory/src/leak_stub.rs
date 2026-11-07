//! Leak sampling left out of the build (MEM-05): without the `leak-sampling` feature the
//! allocator's hooks are empty, so a shipping client or server carries no sampler, table or
//! unwinder calls. [`LeakTracker`] keeps its API so callers build either way; it reports rate 0
//! and refuses a diff.

use crate::MemTag;

/// Return addresses kept per sample.
pub const MAX_FRAMES: usize = 16;
/// Slots in the live-set table.
pub const LEAK_CAPACITY: usize = 1 << 13;
/// Samples the table takes before it is full.
pub const LEAK_LIMIT: usize = LEAK_CAPACITY / 4 * 3;

const NOT_BUILT: &str = "leak sampling is not built in: build euc_memory with leak-sampling";

#[inline(always)]
pub(crate) fn on_alloc(_: *mut u8, _: usize, _: MemTag) {}

#[inline(always)]
pub(crate) fn on_free(_: *mut u8) {}

/// Never made: there is no sample to carry.
pub(crate) enum Moving {}

#[inline(always)]
pub(crate) fn begin_move(_: *mut u8) -> Option<Moving> {
    None
}

#[inline(always)]
pub(crate) fn end_move(_: Option<Moving>, _: *mut u8, _: usize) {}

/// One call site in a [`LeakTracker::diff`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeakSite {
    /// Return addresses, innermost first.
    pub frames: Vec<usize>,
    pub tag: MemTag,
    /// Live bytes the samples stand for: each sample's size times its weight.
    pub live_bytes_estimate: u64,
    pub live_count_estimate: u64,
    /// Samples behind the estimate.
    pub samples: u32,
}

/// What the sampler holds now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeakStats {
    pub sample_rate: u32,
    /// Samples live in the table.
    pub live_samples: usize,
    /// Samples taken since the process started.
    pub taken: u64,
    /// Samples dropped because the table held [`LEAK_LIMIT`] samples.
    pub dropped: u64,
    pub epoch: u64,
}

/// Leak sampling's controls and reports, without the sampler.
pub struct LeakTracker;

impl LeakTracker {
    /// Whether this build has the sampler.
    pub const BUILT: bool = false;

    /// Does nothing: the rate stays 0.
    pub fn set_sample_rate(_rate: u32) {}

    pub fn sample_rate() -> u32 {
        0
    }

    pub fn clear() {}

    pub fn stats() -> LeakStats {
        LeakStats::default()
    }

    /// Does nothing: there are no samples to mark.
    pub fn mark(_name: &str) {}

    pub fn marks() -> Vec<(String, u64)> {
        Vec::new()
    }

    pub fn diff(_from: &str, _to: Option<&str>) -> Result<Vec<LeakSite>, String> {
        Err(NOT_BUILT.to_string())
    }
}
