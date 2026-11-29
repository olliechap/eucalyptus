//! `euc_renderer_vt`: virtual texturing for the renderer (REND-04).
//!
//! A large texture is cooked into pages of `r.vt.page_size` texels with a 4-texel border
//! ([`cook_virtual_texture`], the `MVTX` format in [`format`]). The GPU samples it from a
//! physical atlas of page slots through a mip-chained indirection texture, the page table
//! ([`PageTable`]). A feedback pass at `1/r.vt.feedback_scale` of the view writes the page and
//! mip each pixel wants ([`FeedbackTarget`]); the CPU reads it back a few frames later without
//! waiting, and [`VirtualTextureSystem::update`] ranks what is missing, asks a [`PageSource`]
//! for it (the IO service through [`IoPageSource`]), and places what has arrived in atlas slots,
//! evicting the least recently used ([`PageCache`]). A page that is not resident is sampled
//! from its nearest resident ancestor mip, so a miss never stalls and never shows more than a
//! mip change. [`VT_WGSL`] is the sampling and feedback code a shader includes; [`twin`] is its
//! CPU twin. [`VtTestMaterial`] is a standalone consumer with its own feedback pass.
//!
//! In the renderer (REND-39), [`VirtualTextureFeature`] runs the system each frame and
//! publishes what materials bind ([`VtBindingTable`]); materials sample with `vt_sample`
//! through their own group 3 and write feedback from the visibility buffer's resolve into a
//! storage buffer ([`VT_FEEDBACK_WGSL`]), one pixel of each `r.vt.feedback_scale`² block.
//!
//! Not built yet: compressed pages (REND-40), anisotropic sampling (REND-41), gameplay prefetch
//! and residency budgets (REND-42), the gate on reference hardware (REND-43), runtime-composed
//! pages (REND-44), and the `vt_residency` debug view and the `vt.*` frame report rows
//! (REND-45).

#![forbid(unsafe_code)]

mod cache;
mod cook;
mod feature;
mod feedback;
pub mod format;
mod gpu;
mod io;
mod layout;
mod material;
mod shader;
mod system;
mod table;
pub mod twin;

pub use cache::{PageCache, Placed};
pub use cook::{cook_virtual_texture, srgb_to_linear, VtCookDesc};
pub use feature::{
    SharedVtBindings, VirtualTextureFeature, VirtualTextures, VtBinding, VtBindingTable, VtPages,
    VT_FEATURE, VT_FEEDBACK, VT_FEEDBACK_PASS,
};
pub use feedback::{
    analyse_feedback, feedback_jitter, pack_feedback, resolve_feedback_phase, unpack_feedback,
};
pub use format::{VtAddress, VtHeader, VtIndex, VtPageFormat};
pub use gpu::{atlas_format, FeedbackTarget, VtGpu, FEEDBACK_IN_FLIGHT};
pub use io::{IoPageSource, VtOpen, VT_IO_TAG};
pub use layout::{
    PageKey, VirtualTextureId, VtLayout, VT_BORDER, VT_MAX_MIPS, VT_MAX_PAGES_PER_SIDE,
};
pub use material::{TestPlane, VtTestMaterial};
pub use shader::{VtFeedbackHeader, VtParams, VT_FEEDBACK_WGSL, VT_WGSL};
pub use system::{
    PageArrival, PageSource, PageUpload, TableUpload, VirtualTextureSystem, VtFrame, VtSettings,
    VtStats, ATLAS_SIZE, FAR_DEADLINE_FRAMES, FEEDBACK_SCALE, LATENCY_BUCKETS,
    MAX_REQUESTS_IN_FLIGHT, MAX_UPLOADS_PER_FRAME, NEAR_DEADLINE_FRAMES, NEAR_MIPS, PAGE_SIZE,
    RETRY_FRAMES, STALE_FRAMES,
};
pub use table::{pack_entry, DirtyRect, PageTable, TableEntry, ENTRY_VALID};

/// What can go wrong with a virtual texture.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VtError {
    #[error("virtual texture layout: {0}")]
    Layout(String),
    #[error("cooked virtual texture: {0}")]
    Format(String),
    #[error("virtual texture read: {0}")]
    Io(String),
    #[error("virtual texture GPU: {0}")]
    Gpu(String),
}
