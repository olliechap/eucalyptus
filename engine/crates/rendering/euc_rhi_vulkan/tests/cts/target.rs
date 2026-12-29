//! The CTS's API on the Vulkan backend: `euc_rhi`'s descriptions, caps, errors and handles,
//! with this crate's instance, device, queues, fences and command lists in place of `euc_rhi`'s
//! (the named imports shadow the glob's).

#![allow(unused_imports)]

pub use euc_rhi::*;
pub use euc_rhi_vulkan::{
    probe, CommandEncoder, CommandList, Device, Fence, Instance, PipelineCache, Queue, Readback,
    StagingRing, TextureReadback,
};

/// A native backend keeps none of the `wgpu`-only promises.
macro_rules! wgpu_only {
    ($($item:item)*) => {};
}

/// Instance, device, queues, memory (RHI-10b), staging (RHI-10c), readback and the copy commands
/// (RHI-10d), barriers (RHI-11a), pipelines and compute passes (RHI-12a), and render passes and
/// markers (RHI-12b) are built: an item that needs only those is kept. Timestamp pools, breadcrumbs
/// and device loss (`timestamps`, RHI-12c) drop their tests. As a slice lands, its area joins the
/// kept ones.
macro_rules! needs {
    (; $($item:item)*) => { $($item)* };
    (memory $(, $area:ident)*; $($item:item)*) => { needs! { $($area),*; $($item)* } };
    (staging $(, $area:ident)*; $($item:item)*) => { needs! { $($area),*; $($item)* } };
    (readback $(, $area:ident)*; $($item:item)*) => { needs! { $($area),*; $($item)* } };
    (copies $(, $area:ident)*; $($item:item)*) => { needs! { $($area),*; $($item)* } };
    (pipelines $(, $area:ident)*; $($item:item)*) => { needs! { $($area),*; $($item)* } };
    (compute $(, $area:ident)*; $($item:item)*) => { needs! { $($area),*; $($item)* } };
    (commands $(, $area:ident)*; $($item:item)*) => { needs! { $($area),*; $($item)* } };
    ($($area:ident),+; $($item:item)*) => {};
}

pub(crate) use {needs, wgpu_only};
