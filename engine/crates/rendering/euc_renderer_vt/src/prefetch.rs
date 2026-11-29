//! Gameplay hints (REND-42): pages wanted before any feedback asks for them.
//!
//! A hint names a region of one texture, the finest mip wanted there and the frame it is
//! wanted by: a fast-travel destination, the next stretch of a cutscene's camera path. The
//! system asks for the region's pages coarse first, behind every page feedback asks for, and
//! holds them resident until `r.vt.prefetch_hold_frames` after the due frame, or until the
//! hint is cancelled or replaced. See [`crate::VirtualTextureSystem::prefetch`] for the rules.

use crate::layout::{VirtualTextureId, VtLayout};

/// A rectangle of a texture in texture coordinates, 0 to 1 on each axis, edges included.
/// Coordinates outside are clamped: split a wrapped region into two hints.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct VtRegion {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl VtRegion {
    /// The whole texture.
    pub const WHOLE: Self = Self {
        min: [0.0, 0.0],
        max: [1.0, 1.0],
    };

    pub fn new(min: [f32; 2], max: [f32; 2]) -> Self {
        Self { min, max }
    }

    /// The square of `radius` around `center`, in texture coordinates.
    pub fn around(center: [f32; 2], radius: f32) -> Self {
        Self {
            min: [center[0] - radius, center[1] - radius],
            max: [center[0] + radius, center[1] + radius],
        }
    }

    /// The pages of `mip` the region touches, as `(x0, y0, x1, y1)` with both ends included.
    /// `None` for an empty or non-finite region.
    pub fn pages(&self, layout: &VtLayout, mip: u8) -> Option<(u32, u32, u32, u32)> {
        let finite = self.min.iter().chain(&self.max).all(|v| v.is_finite());
        if !finite || self.min[0] > self.max[0] || self.min[1] > self.max[1] {
            return None;
        }
        let (pw, ph) = layout.pages(mip);
        let (mw, mh) = layout.mip_size(mip);
        let page = layout.page_texels as f32;
        let cell = |v: f32, size: u32, pages: u32| -> u32 {
            let p = (v.clamp(0.0, 1.0) * size as f32 / page).floor();
            (p as u32).min(pages - 1)
        };
        Some((
            cell(self.min[0], mw, pw),
            cell(self.min[1], mh, ph),
            cell(self.max[0], mw, pw),
            cell(self.max[1], mh, ph),
        ))
    }
}

/// A hint's handle: cancel or replace it with this.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PrefetchId(pub u64);

/// What a hint asks for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct VtPrefetch {
    pub vt: VirtualTextureId,
    pub region: VtRegion,
    /// The finest mip wanted; every coarser mip over the region is asked for first.
    pub mip: u8,
    /// The frame the pages are wanted by. The renderer's frame counter: the same one
    /// [`crate::VirtualTextureSystem::update`] is given, so a hint replays with the frames.
    pub due_frame: u64,
}

/// How far a hint has got.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct PrefetchStatus {
    /// Pages the hint covers, every mip from its own to the top.
    pub pages: u32,
    /// Of those, resident now.
    pub resident: u32,
    pub due_frame: u64,
}

impl PrefetchStatus {
    /// Every page the hint covers is resident.
    pub fn ready(&self) -> bool {
        self.resident == self.pages
    }
}
