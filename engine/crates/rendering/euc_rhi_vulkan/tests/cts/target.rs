//! The CTS's API on the Vulkan backend: `euc_rhi`'s descriptions, caps, errors and handles,
//! with this crate's instance, device, queues, fences and command lists in place of `euc_rhi`'s
//! (the named imports shadow the glob's).

#![allow(unused_imports)]

pub use euc_rhi::*;
pub use euc_rhi_vulkan::{
    probe, CommandEncoder, CommandList, Device, Fence, Instance, Queue, StagingRing,
};

/// A native backend keeps none of the `wgpu`-only promises.
macro_rules! wgpu_only {
    ($($item:item)*) => {};
}

/// Instance, device, queues, memory (RHI-10b) and staging (RHI-10c) are built: an item that
/// needs only those is kept. Readback (RHI-10d), recording checks (RHI-11) and pipelines
/// (RHI-12) drop their tests. As a slice lands, its area joins the kept arms.
macro_rules! needs {
    (memory; $($item:item)*) => { $($item)* };
    (staging; $($item:item)*) => { $($item)* };
    (memory, staging; $($item:item)*) => { $($item)* };
    ($($area:ident),+; $($item:item)*) => {};
}

pub(crate) use {needs, wgpu_only};
