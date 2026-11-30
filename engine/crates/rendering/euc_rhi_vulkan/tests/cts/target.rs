//! The CTS's API on the Vulkan backend: `euc_rhi`'s descriptions, caps, errors and handles,
//! with this crate's instance, device, queues, fences and command lists in place of `euc_rhi`'s
//! (the named imports shadow the glob's).

#![allow(unused_imports)]

pub use euc_rhi::*;
pub use euc_rhi_vulkan::{probe, CommandEncoder, CommandList, Device, Fence, Instance, Queue};

/// A native backend keeps none of the `wgpu`-only promises.
macro_rules! wgpu_only {
    ($($item:item)*) => {};
}

/// Instance, device, queues and memory (RHI-10b) are built: an item that needs only `memory`
/// is kept. Staging and copies (RHI-10c), readback (RHI-10d), recording checks (RHI-11) and
/// pipelines (RHI-12) drop their tests. As a slice lands, its area joins the kept arm.
macro_rules! needs {
    (memory; $($item:item)*) => { $($item)* };
    ($($area:ident),+; $($item:item)*) => {};
}

pub(crate) use {needs, wgpu_only};
