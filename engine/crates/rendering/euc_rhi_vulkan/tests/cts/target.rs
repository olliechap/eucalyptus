//! The CTS's API on the Vulkan backend: `euc_rhi`'s descriptions, caps and errors, with this
//! crate's instance, device, queues, fences and command lists in place of `euc_rhi`'s (the
//! named imports shadow the glob's).

#![allow(unused_imports)]

pub use euc_rhi::*;
pub use euc_rhi_vulkan::{probe, CommandEncoder, CommandList, Device, Fence, Instance, Queue};

/// A native backend keeps none of the `wgpu`-only promises.
macro_rules! wgpu_only {
    ($($item:item)*) => {};
}

/// No area past instance, device and queues is built yet: memory (RHI-10b), staging, readback
/// and copies (RHI-10c), recording checks (RHI-11) and pipelines (RHI-12) drop their tests.
/// As a slice lands, its area's arm keeps the items, as `target.rs` in `euc_rhi` does.
macro_rules! needs {
    ($($area:ident),+; $($item:item)*) => {};
}

pub(crate) use {needs, wgpu_only};
