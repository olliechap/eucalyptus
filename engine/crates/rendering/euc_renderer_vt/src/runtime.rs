//! Runtime virtual textures and the stamp queue (REND-44).
//!
//! A runtime virtual texture has no cooked file: its pages are composed on the GPU by the crate
//! that owns its content (terrain's composer, TERR-06, is the first), through a
//! [`VtPageProducer`]. The system decides which pages are wanted exactly as it does for a
//! cooked texture (feedback, the top mip, hints), but instead of asking a page source it
//! places a missing page in an atlas slot at once and hands the producer a [`VtPageRequest`]:
//! which page, which slot, and what part of the texture the slot's texels cover. The producer
//! adds passes to the frame's graph that draw those slots ([`VtPageProducer::compose_pages`]),
//! at most `r.vt.max_composed_per_frame` pages a frame for each producer. The page table
//! points at the slot in the same frame: the composing passes run at
//! [`euc_renderer::InsertionPoint::PreDepth`] in the frame's first view, before any material
//! samples the atlas.
//!
//! [`crate::VirtualTextureSystem::invalidate`] marks a region stale: its resident pages are
//! composed again in their own slots, with no gap in what is shown. A stale page goes after
//! every missing page of its texture, so the coarse picture fills first.
//!
//! Persistent marks (tyre tracks, scorch) go through the stamp queue: vfx calls
//! [`crate::VirtualTextureSystem::stamp`], and the next update hands each stamp to every
//! runtime texture with a world area ([`VtWorldArea`]) that its footprint touches and whose
//! producer takes stamps ([`VtPageProducer::accept_stamps`]); the pages under the footprint go
//! stale, so the producer, which stored the stamps, draws them in.

use euc_asset_db::AssetId;
use euc_math::{Vec2, Vec3, WorldPos};
use euc_renderer::RenderGraph;
use euc_rhi::{Device, Format, ShaderLibrary};

use crate::format::{VtAddress, VtHeader, VtPageFormat};
use crate::layout::{PageKey, VtLayout, VT_BORDER};
use crate::prefetch::VtRegion;
use crate::VtError;

/// The most pages one producer is asked to compose in a frame, at the default.
pub const DEFAULT_MAX_COMPOSED_PER_FRAME: u32 = 64;

/// What a runtime virtual texture is: its size, page format and, when stamps may land on it,
/// the world rectangle it covers.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct VirtualTextureDesc {
    /// Texels a side at mip 0: powers of two, at least a page.
    pub width: u32,
    pub height: u32,
    /// An uncompressed format: producers draw into the atlas, and a block atlas is not a
    /// render target.
    pub format: VtPageFormat,
    /// How a page's border reads past the texture's edge; the producer applies it
    /// ([`VtPageRequest::texel_uv`]).
    pub address: VtAddress,
    /// What a sample returns before the top mip is composed, as [`VtHeader::fallback`].
    pub fallback: [u8; 8],
    /// The ground the texture covers. `None`: no stamps land on it.
    pub area: Option<VtWorldArea>,
    /// The most pages its producer is asked for in a frame, below
    /// `r.vt.max_composed_per_frame`: the owner's own cap (terrain's
    /// `terrain.vt_pages_per_frame`). `None`: the renderer's cap alone.
    pub max_composed_per_frame: Option<u32>,
}

impl VirtualTextureDesc {
    /// A texture of `width` × `height` texels in `format`, clamped, with a black fallback and
    /// no area.
    pub fn new(width: u32, height: u32, format: VtPageFormat) -> Self {
        Self {
            width,
            height,
            format,
            address: VtAddress::Clamp,
            fallback: [0, 0, 0, 255, 0, 0, 0, 0],
            area: None,
            max_composed_per_frame: None,
        }
    }

    pub fn with_area(self, area: VtWorldArea) -> Self {
        Self {
            area: Some(area),
            ..self
        }
    }

    pub fn with_address(self, address: VtAddress) -> Self {
        Self { address, ..self }
    }

    /// The texture with its own cap on pages composed a frame (at least one).
    pub fn with_compose_cap(self, pages: u32) -> Self {
        Self {
            max_composed_per_frame: Some(pages.max(1)),
            ..self
        }
    }

    /// The header the system and the GPU keep for it: the layout at `page_texels`, and no file.
    pub fn header(&self, page_texels: u32) -> Result<VtHeader, VtError> {
        if self.format.is_block() || self.format == VtPageFormat::Rgb9e5Ufloat {
            return Err(VtError::Layout(format!(
                "a runtime virtual texture in {:?}: producers draw pages, so its format must be \
                 one a pass can render to",
                self.format
            )));
        }
        if let Some(area) = &self.area
            && !area.is_valid()
        {
            return Err(VtError::Layout(format!(
                "a runtime virtual texture's area {area:?} is empty or not finite"
            )));
        }
        let layout = VtLayout::new(self.width, self.height, page_texels, VT_BORDER)?;
        Ok(VtHeader {
            layout,
            format: self.format,
            address: self.address,
            fallback: self.fallback,
            total_bytes: 0,
        })
    }
}

/// A rectangle of the ground plane (world x and z) that a runtime texture covers: texture
/// coordinate u runs along +x from `min`, v along +z, over `size_m` metres.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct VtWorldArea {
    /// The corner at texture coordinate (0, 0); its `y` is not used.
    pub min: WorldPos,
    /// Metres along x and z.
    pub size_m: [f64; 2],
}

impl VtWorldArea {
    pub fn new(min: WorldPos, size_m: [f64; 2]) -> Self {
        Self { min, size_m }
    }

    fn is_valid(&self) -> bool {
        let m = self.min.0;
        [m.x, m.z, self.size_m[0], self.size_m[1]]
            .iter()
            .all(|v| v.is_finite())
            && self.size_m[0] > 0.0
            && self.size_m[1] > 0.0
    }

    /// The texture coordinate of a world position.
    pub fn uv(&self, pos: WorldPos) -> [f64; 2] {
        [
            (pos.0.x - self.min.0.x) / self.size_m[0],
            (pos.0.z - self.min.0.z) / self.size_m[1],
        ]
    }

    /// The world position (x and z; y is `min`'s) of a texture coordinate.
    pub fn world(&self, uv: [f64; 2]) -> WorldPos {
        let mut p = self.min;
        p.0.x += uv[0] * self.size_m[0];
        p.0.z += uv[1] * self.size_m[1];
        p
    }

    /// The region of the texture a stamp's footprint can touch: the square around its centre
    /// that holds the stamp at any rotation. `None` when it misses the area or is not finite.
    pub fn stamp_region(&self, stamp: &VtStamp) -> Option<VtRegion> {
        let half = 0.5 * f64::from(stamp.size_m.length());
        if !half.is_finite() || half < 0.0 {
            return None;
        }
        let c = self.uv(stamp.pos);
        let r = [half / self.size_m[0], half / self.size_m[1]];
        let min = [c[0] - r[0], c[1] - r[1]];
        let max = [c[0] + r[0], c[1] + r[1]];
        let finite = min.iter().chain(&max).all(|v| v.is_finite());
        if !finite || max[0] < 0.0 || max[1] < 0.0 || min[0] > 1.0 || min[1] > 1.0 {
            return None;
        }
        Some(VtRegion::new(
            [min[0] as f32, min[1] as f32],
            [max[0] as f32, max[1] as f32],
        ))
    }
}

/// A persistent mark that vfx stamps into runtime textures: a tyre track's segment, a scorch.
/// The decal is an opaque asset here; the producer that takes the stamp knows what to draw.
#[derive(Clone, Copy, Debug, PartialEq, euc_reflect::Reflect)]
#[reflect(path = "euc_renderer_vt::VtStamp")]
pub struct VtStamp {
    pub decal: AssetId,
    /// The footprint's centre.
    pub pos: WorldPos,
    /// The surface normal the decal is projected along.
    pub normal: Vec3,
    /// Radians about the normal.
    pub rotation: f32,
    /// The footprint's width and length in metres.
    pub size_m: Vec2,
    /// Picks among a decal's variants, so a replay draws the same marks. A `u32`, not the
    /// sketch's `u64`: reflection has no 64-bit integers.
    pub seed: u32,
}

/// Why a page is composed.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum VtCompose {
    /// The page was not resident: its slot holds nothing of it yet.
    Missing,
    /// The page is resident and stale ([`crate::VirtualTextureSystem::invalidate`], a stamp):
    /// drawn again in the slot it has.
    Stale,
}

/// One page a producer draws this frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VtPageRequest {
    pub key: PageKey,
    pub why: VtCompose,
    /// The atlas slot the system assigned.
    pub slot: u16,
    /// The slot's top-left texel in the atlas, and its side (`page_texels + 2 × border`).
    pub atlas_origin: [u32; 2],
    pub slot_texels: u32,
    /// The mip texel the slot's top-left texel is: the page's first texel less the border. It
    /// may be negative, or past the mip's edge, on the texture's border.
    pub texel_origin: [i64; 2],
    /// The size of the page's mip in texels.
    pub mip_size: [u32; 2],
}

impl VtPageRequest {
    /// The request for `key` in `slot` of an atlas of `slots_per_side` slots a side.
    pub fn new(
        key: PageKey,
        why: VtCompose,
        slot: u16,
        layout: &VtLayout,
        slots_per_side: u32,
    ) -> Self {
        let s = layout.slot_texels();
        let (ax, ay) = crate::twin::slot_origin(slot, slots_per_side, s);
        let page = i64::from(layout.page_texels);
        let border = i64::from(layout.border);
        let (mw, mh) = layout.mip_size(key.mip);
        Self {
            key,
            why,
            slot,
            atlas_origin: [ax, ay],
            slot_texels: s,
            texel_origin: [
                i64::from(key.x) * page - border,
                i64::from(key.y) * page - border,
            ],
            mip_size: [mw, mh],
        }
    }

    /// The texture coordinate of the centre of the slot's texel `(i, j)`, after `address`:
    /// what the cook would have read there ([`crate::cook_virtual_texture`]).
    pub fn texel_uv(&self, i: u32, j: u32, address: VtAddress) -> [f32; 2] {
        let axis = |origin: i64, k: u32, size: u32| {
            let t = address.apply(origin + i64::from(k), size);
            (t as f32 + 0.5) / size as f32
        };
        [
            axis(self.texel_origin[0], i, self.mip_size[0]),
            axis(self.texel_origin[1], j, self.mip_size[1]),
        ]
    }

    /// The texture coordinates of the slot's outer edges, border included and before any
    /// address mode: a producer drawing a quad over the slot maps it to this rectangle.
    pub fn uv_rect(&self) -> ([f32; 2], [f32; 2]) {
        let edge = |t: i64, size: u32| t as f32 / size as f32;
        let s = i64::from(self.slot_texels);
        (
            [
                edge(self.texel_origin[0], self.mip_size[0]),
                edge(self.texel_origin[1], self.mip_size[1]),
            ],
            [
                edge(self.texel_origin[0] + s, self.mip_size[0]),
                edge(self.texel_origin[1] + s, self.mip_size[1]),
            ],
        )
    }
}

/// What a producer has while it adds its passes.
pub struct VtComposeContext<'a> {
    pub device: &'a Device,
    pub shaders: &'a ShaderLibrary,
    pub frame: u64,
    /// The graph name of the atlas the pages go into, imported for this frame. Look it up in a
    /// pass's setup (`PassBuilder::texture`), so the passes of several producers chain, and
    /// draw into it as a colour target with `LoadOp::Load`, inside each page's slot
    /// ([`VtPageRequest::atlas_origin`]).
    pub atlas: &'static str,
    pub atlas_format: Format,
    /// Texels a side of the atlas.
    pub atlas_side: u32,
}

/// Implemented by the crate that owns a runtime texture's content (terrain first).
pub trait VtPageProducer: Send + 'static {
    /// Adds passes that draw `pages` into the atlas slots the system assigned, this frame. A
    /// missing page's slot holds whatever was there before; every texel of the slot,
    /// border included, is the producer's to write. Called once a frame at most, with pages
    /// in the order the system ranked them.
    fn compose_pages(
        &mut self,
        pages: &[VtPageRequest],
        graph: &mut RenderGraph,
        ctx: &VtComposeContext<'_>,
    );

    /// Takes persistent marks whose footprint touches the texture's area; the producer stores
    /// them and draws them when it composes. Return false to refuse them: then nothing is
    /// invalidated. Refuses by default.
    fn accept_stamps(&mut self, _stamps: &[VtStamp]) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use euc_math::DVec3;

    use super::*;
    use crate::layout::VirtualTextureId;

    fn layout() -> VtLayout {
        VtLayout::new(512, 256, 128, VT_BORDER).unwrap()
    }

    #[test]
    fn block_formats_are_refused() {
        let desc = VirtualTextureDesc::new(512, 512, VtPageFormat::Bc7Srgb);
        assert!(desc.header(128).is_err());
        let ok = VirtualTextureDesc::new(512, 512, VtPageFormat::Rgba8Srgb);
        let header = ok.header(128).unwrap();
        assert_eq!(header.total_bytes, 0);
        assert_eq!(header.layout.page_texels, 128);
    }

    #[test]
    fn an_empty_area_is_refused() {
        let desc = VirtualTextureDesc::new(512, 512, VtPageFormat::Rgba8Unorm)
            .with_area(VtWorldArea::new(WorldPos::ORIGIN, [0.0, 10.0]));
        assert!(desc.header(128).is_err());
    }

    #[test]
    fn a_request_names_its_slot_and_texels() {
        let key = PageKey::new(VirtualTextureId(0), 1, 1, 0);
        let r = VtPageRequest::new(key, VtCompose::Missing, 5, &layout(), 4);
        assert_eq!(r.slot_texels, 136);
        assert_eq!(r.atlas_origin, [136, 136]);
        assert_eq!(r.texel_origin, [124, -4]);
        assert_eq!(r.mip_size, [256, 128]);
        // The border wraps or clamps as the cook reads it.
        let clamp = r.texel_uv(0, 0, VtAddress::Clamp);
        assert_eq!(clamp, [124.5 / 256.0, 0.5 / 128.0]);
        let wrap = r.texel_uv(0, 0, VtAddress::Wrap);
        assert_eq!(wrap, [124.5 / 256.0, 124.5 / 128.0]);
        let (min, max) = r.uv_rect();
        assert_eq!(min, [124.0 / 256.0, -4.0 / 128.0]);
        assert_eq!(max, [260.0 / 256.0, 132.0 / 128.0]);
    }

    #[test]
    fn a_stamp_finds_its_region() {
        let area = VtWorldArea::new(WorldPos(DVec3::new(-50.0, 3.0, 100.0)), [100.0, 200.0]);
        let stamp = |x: f64, z: f64, size: f32| VtStamp {
            decal: AssetId::NONE,
            pos: WorldPos(DVec3::new(x, 0.0, z)),
            normal: Vec3::Y,
            rotation: 0.3,
            size_m: Vec2::new(size, 0.0),
            seed: 1,
        };
        let r = area.stamp_region(&stamp(0.0, 200.0, 4.0)).unwrap();
        assert!((r.min[0] - 0.48).abs() < 1e-6 && (r.max[0] - 0.52).abs() < 1e-6);
        assert!((r.min[1] - 0.49).abs() < 1e-6 && (r.max[1] - 0.51).abs() < 1e-6);
        assert!(area.stamp_region(&stamp(500.0, 200.0, 4.0)).is_none());
        assert!(area.stamp_region(&stamp(f64::NAN, 200.0, 4.0)).is_none());
        // A stamp over the edge still touches the area.
        assert!(area.stamp_region(&stamp(-51.0, 200.0, 4.0)).is_some());
        let back = area.world([0.5, 0.5]);
        assert_eq!((back.0.x, back.0.z), (0.0, 200.0));
    }
}
