//! GPU timestamps.
//!
//! A [`TimestampPool`] holds query slots. Passes write into them through
//! [`crate::PassTimestamps`] or [`crate::CommandEncoder::write_timestamp`];
//! [`crate::CommandEncoder::resolve_timestamps`] moves them into the pool's buffer and
//! [`crate::Device::read_timestamps`] returns them as nanoseconds. Adapters without timestamps
//! report `DeviceCaps::timestamps == false` and pool creation returns
//! [`crate::RhiError::Unsupported`].

use crate::handle::handle_type;

handle_type!(
    /// A pool of timestamp query slots.
    TimestampPool
);

/// One slot of a timestamp pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GpuTimestamp {
    pub pool: TimestampPool,
    pub index: u32,
}

impl TimestampPool {
    /// The slot at `index`.
    pub fn at(self, index: u32) -> GpuTimestamp {
        GpuTimestamp { pool: self, index }
    }
}

pub(crate) struct TimestampEntry {
    pub(crate) set: wgpu::QuerySet,
    pub(crate) resolve: wgpu::Buffer,
    /// Where a resolve from a `first` that is not 256-byte aligned lands before its copy.
    pub(crate) scratch: wgpu::Buffer,
    pub(crate) count: u32,
}
