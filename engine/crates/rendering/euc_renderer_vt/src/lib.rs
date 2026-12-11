//! `euc_renderer_vt`: virtual texturing for the renderer (REND-04).
//!
//! A large texture is cooked into pages of `r.vt.page_size` texels with a 4-texel border
//! ([`cook_virtual_texture`], the `MVTX` format in [`format`](mod@format)). The GPU samples it from a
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
//! Gameplay hints and residency budgets (REND-42): [`VirtualTextureSystem::prefetch`] asks for
//! a region's pages ahead of feedback without ever starving it, per-texture weights
//! ([`VirtualTextureSystem::set_weight`]) shift what stays resident, and the atlas follows a
//! budget and memory pressure ([`VtBudget`]), shrinking and growing on the GPU without a wait.
//! [`VirtualTextures::charge_to`] charges it to `ResidencyManager`'s texture budget.
//!
//! Compressed pages (REND-40): pages cook to BC7, BC5 or BC6H ([`VtPageFormat`],
//! [`cook_virtual_texture_hdr`] for HDR) and stream into an atlas of that block format, a
//! quarter of RGBA8's memory; a device without BC holds the uncompressed format and transcodes
//! each page as it lands ([`decode_page`]). [`VirtualTextureFeature`] keeps one atlas per page
//! format.
//!
//! Runtime textures (REND-44): [`VirtualTextureSystem::create_runtime`] adds a texture whose
//! pages a [`VtPageProducer`] composes on the GPU into the slots the system assigns, at most
//! `r.vt.max_composed_per_frame` a frame; [`VirtualTextureSystem::invalidate`] has a region
//! composed again, and the stamp queue ([`VirtualTextureSystem::stamp`],
//! [`VtPageProducer::accept_stamps`]) carries persistent marks from vfx to the producers whose
//! area they land on.
//!
//! Not built yet: the gate on reference hardware (REND-43).

#![forbid(unsafe_code)]

mod budget;
mod cache;
mod cook;
mod feature;
mod feedback;
pub mod format;
mod gpu;
mod io;
mod layout;
mod material;
mod prefetch;
mod runtime;
mod shader;
mod system;
mod table;
pub mod twin;

pub use budget::{atlas_asset_id, pressure_pct, AtlasCharge, VtBudget};
pub use cache::{default_order, Moved, PageCache, Placed};
pub use cook::{cook_virtual_texture, cook_virtual_texture_hdr, srgb_to_linear, VtCookDesc};
pub use euc_asset_pipeline::Bc7Quality;
pub use feature::{
    SharedVtBindings, VirtualTextureFeature, VirtualTextures, VtBinding, VtBindingTable, VtPages,
    VT_FEATURE, VT_FEEDBACK, VT_FEEDBACK_PASS,
};
pub use feedback::{
    analyse_feedback, feedback_jitter, pack_feedback, resolve_feedback_phase, unpack_feedback,
};
pub use format::{decode_page, VtAddress, VtFormatError, VtHeader, VtIndex, VtPageFormat};
pub use gpu::{atlas_format, atlas_page_format, FeedbackTarget, VtGpu, FEEDBACK_IN_FLIGHT};
pub use io::{IoPageSource, VtOpen, VT_IO_TAG};
pub use layout::{
    layout_contains, PageKey, VirtualTextureId, VtLayout, VT_BORDER, VT_MAX_MIPS,
    VT_MAX_PAGES_PER_SIDE,
};
pub use material::{TestPlane, VtTestMaterial};
pub use prefetch::{PrefetchId, PrefetchStatus, VtPrefetch, VtRegion};
pub use runtime::{
    VirtualTextureDesc, VtCompose, VtComposeContext, VtPageProducer, VtPageRequest, VtStamp,
    VtWorldArea, DEFAULT_MAX_COMPOSED_PER_FRAME,
};
pub use shader::{VtFeedbackHeader, VtParams, VT_FEEDBACK_WGSL, VT_RESIDENCY_WGSL, VT_WGSL};
pub use system::{
    weight_bias, AtlasResize, PageArrival, PageSource, PageUpload, TableUpload,
    VirtualTextureSystem, VtFrame, VtSettings, VtStats, ANISOTROPY, ATLAS_SIZE,
    FAR_DEADLINE_FRAMES, FEEDBACK_SCALE, LATENCY_BUCKETS, MAX_COMPOSED_PER_FRAME,
    MAX_REQUESTS_IN_FLIGHT, MAX_UPLOADS_PER_FRAME, MAX_WEIGHT_MIPS, NEAR_DEADLINE_FRAMES,
    NEAR_MIPS, PAGE_SIZE, PREFETCH_ATLAS_DIVISOR, PREFETCH_HOLD_FRAMES, PREFETCH_MAX_IN_FLIGHT,
    PREFETCH_PROTECT_FRAMES, PRESSURE_CRITICAL_PCT, PRESSURE_HARD_PCT, PRESSURE_RECOVER_FRAMES,
    PRESSURE_SOFT_PCT, RETRY_FRAMES, STALE_FRAMES, TEXTURE_BUDGET_PCT,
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

/// The layout and format errors of `euc_asset_format::vt` keep their variant and message.
impl From<VtFormatError> for VtError {
    fn from(e: VtFormatError) -> Self {
        match e {
            VtFormatError::Layout(why) => VtError::Layout(why),
            VtFormatError::Format(why) => VtError::Format(why),
        }
    }
}
