//! The CPU twin of the sampling function in [`crate::VT_WGSL`], and a CPU copy of the atlas for
//! it to read. Tests compare the GPU against it, and check misses against the reference
//! texture with it.

use crate::cook::srgb_to_linear;
use crate::format::{VtAddress, VtPageFormat};
use crate::layout::{VirtualTextureId, VtLayout};
use crate::system::{VirtualTextureSystem, VtFrame, VtSettings};
use crate::table::{PageTable, TableEntry};

/// A CPU copy of the physical atlas, filled from each frame's uploads.
#[derive(Clone, Debug)]
pub struct CpuAtlas {
    pub side: u32,
    pub slot_texels: u32,
    pub slots_per_side: u32,
    pub format: VtPageFormat,
    pub texels: Vec<u8>,
}

impl CpuAtlas {
    pub fn new(settings: &VtSettings, format: VtPageFormat) -> Self {
        let side = settings.atlas_size;
        Self {
            side,
            slot_texels: settings.slot_texels(),
            slots_per_side: settings.slots_per_side(),
            format,
            texels: vec![0; side as usize * side as usize * 4],
        }
    }

    /// Writes a frame's uploads into their slots, after resizing as the frame does: the
    /// twin of [`crate::VtGpu::resize`].
    pub fn apply(&mut self, frame: &VtFrame) {
        let s = self.slot_texels as usize;
        if let Some(r) = &frame.resize {
            let mut texels = vec![0u8; r.side as usize * r.side as usize * 4];
            for &(from, to) in &r.moves {
                let (fx, fy) = slot_origin(from, self.slots_per_side, self.slot_texels);
                let (tx, ty) = slot_origin(to, r.slots_per_side, self.slot_texels);
                for row in 0..s {
                    let src = ((fy as usize + row) * self.side as usize + fx as usize) * 4;
                    let dst = ((ty as usize + row) * r.side as usize + tx as usize) * 4;
                    texels[dst..dst + s * 4].copy_from_slice(&self.texels[src..src + s * 4]);
                }
            }
            self.texels = texels;
            self.side = r.side;
            self.slots_per_side = r.slots_per_side;
        }
        for upload in &frame.uploads {
            let (sx, sy) = slot_origin(upload.slot, self.slots_per_side, self.slot_texels);
            for row in 0..s {
                let dst = ((sy as usize + row) * self.side as usize + sx as usize) * 4;
                self.texels[dst..dst + s * 4]
                    .copy_from_slice(&upload.bytes[row * s * 4..(row + 1) * s * 4]);
            }
        }
    }

    /// One texel as linear floats, clamped to the atlas.
    fn texel(&self, x: i64, y: i64) -> [f32; 4] {
        let x = x.clamp(0, i64::from(self.side) - 1) as usize;
        let y = y.clamp(0, i64::from(self.side) - 1) as usize;
        let at = (y * self.side as usize + x) * 4;
        let t = &self.texels[at..at + 4];
        decode(self.format, t)
    }

    /// A bilinear sample at `(x, y)` in texels (texel centres at `.5`), clamped to the atlas,
    /// as a linear sampler takes it.
    pub fn bilinear(&self, x: f32, y: f32) -> [f32; 4] {
        bilinear_with(x, y, |x, y| self.texel(x, y))
    }
}

/// A texel as linear floats.
pub fn decode(format: VtPageFormat, t: &[u8]) -> [f32; 4] {
    let mut out = [0.0; 4];
    for c in 0..4 {
        out[c] = if format == VtPageFormat::Rgba8Srgb && c < 3 {
            srgb_to_linear(t[c])
        } else {
            f32::from(t[c]) / 255.0
        };
    }
    out
}

/// Bilinear filtering of `texel` at `(x, y)` in texels, texel centres at `.5`.
pub fn bilinear_with(x: f32, y: f32, texel: impl Fn(i64, i64) -> [f32; 4]) -> [f32; 4] {
    let (u, v) = (x - 0.5, y - 0.5);
    let (x0, y0) = (u.floor(), v.floor());
    let (fx, fy) = (u - x0, v - y0);
    let (x0, y0) = (x0 as i64, y0 as i64);
    let a = texel(x0, y0);
    let b = texel(x0 + 1, y0);
    let c = texel(x0, y0 + 1);
    let d = texel(x0 + 1, y0 + 1);
    std::array::from_fn(|i| {
        let top = a[i] + (b[i] - a[i]) * fx;
        let bottom = c[i] + (d[i] - c[i]) * fx;
        top + (bottom - top) * fy
    })
}

/// The texel at which a slot's page (with its border) starts in the atlas.
pub fn slot_origin(slot: u16, slots_per_side: u32, slot_texels: u32) -> (u32, u32) {
    let s = u32::from(slot);
    (
        (s % slots_per_side) * slot_texels,
        (s / slots_per_side) * slot_texels,
    )
}

/// The texture coordinate brought inside 0..1 by the address mode.
pub fn address_uv(address: VtAddress, uv: [f32; 2]) -> [f32; 2] {
    match address {
        VtAddress::Clamp => [uv[0].clamp(0.0, 1.0), uv[1].clamp(0.0, 1.0)],
        VtAddress::Wrap => [uv[0] - uv[0].floor(), uv[1] - uv[1].floor()],
    }
}

/// A bilinear sample of mip `mip` through the page table: the twin of `vt_sample_mip`.
pub fn sample_mip(
    system: &VirtualTextureSystem,
    atlas: &CpuAtlas,
    id: VirtualTextureId,
    uv: [f32; 2],
    mip: u8,
) -> [f32; 4] {
    let (Some(header), Some(table)) = (system.header(id), system.table(id)) else {
        return [0.0; 4];
    };
    let layout = header.layout;
    let uv = address_uv(header.address, uv);
    let page = layout.page_texels;
    let (pw, ph) = layout.pages(mip);
    let (mw, mh) = layout.mip_size(mip);
    let px = ((uv[0] * mw as f32 / page as f32).floor() as u32).min(pw - 1);
    let py = ((uv[1] * mh as f32 / page as f32).floor() as u32).min(ph - 1);
    let Some(entry) = table.entry(mip, px, py) else {
        return decode(header.format, &header.fallback);
    };
    let shift = entry.mip - mip;
    let (rx, ry) = (px >> shift, py >> shift);
    let (rw, rh) = layout.mip_size(entry.mip);
    let local_x = uv[0] * rw as f32 - (rx * page) as f32;
    let local_y = uv[1] * rh as f32 - (ry * page) as f32;
    let local_x = local_x.clamp(0.0, page as f32);
    let local_y = local_y.clamp(0.0, page as f32);
    let (sx, sy) = slot_origin(entry.slot, atlas.slots_per_side, atlas.slot_texels);
    atlas.bilinear(
        sx as f32 + layout.border as f32 + local_x,
        sy as f32 + layout.border as f32 + local_y,
    )
}

/// A trilinear sample at level of detail `lod`: the twin of `vt_sample_lod`.
pub fn sample_lod(
    system: &VirtualTextureSystem,
    atlas: &CpuAtlas,
    id: VirtualTextureId,
    uv: [f32; 2],
    lod: f32,
) -> [f32; 4] {
    let Some(layout) = system.layout(id) else {
        return [0.0; 4];
    };
    let (m0, m1, t) = trilinear_levels(&layout, lod);
    let a = sample_mip(system, atlas, id, uv, m0);
    let b = sample_mip(system, atlas, id, uv, m1);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// The two mips a level of detail blends and the weight of the coarser.
pub fn trilinear_levels(layout: &VtLayout, lod: f32) -> (u8, u8, f32) {
    let top = f32::from(layout.top_mip());
    let l = lod.clamp(0.0, top);
    let m0 = l.floor();
    let m1 = (m0 + 1.0).min(top);
    (m0 as u8, m1 as u8, l - m0)
}

/// The level of detail of a pixel whose texture coordinate changes by `ddx` and `ddy` to its
/// neighbours: the twin of `vt_lod`.
pub fn lod_from_derivatives(layout: &VtLayout, ddx: [f32; 2], ddy: [f32; 2], bias: f32) -> f32 {
    let (w, h) = (layout.width as f32, layout.height as f32);
    let a = [ddx[0] * w, ddx[1] * h];
    let b = [ddy[0] * w, ddy[1] * h];
    let rho2 = (a[0] * a[0] + a[1] * a[1]).max(b[0] * b[0] + b[1] * b[1]);
    0.5 * rho2.max(1e-12).log2() + bias
}

/// What the `vt_residency` debug view shows for a pixel (REND-45): how many mips coarser than
/// it asks for a sample reads. The class numbers are the shader's, and index
/// `euc_renderer::VT_RESIDENCY_LEGEND`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum VtResidency {
    Resident = 0,
    OneCoarser = 1,
    TwoCoarser = 2,
    /// Three or more mips coarser.
    Coarser = 3,
    /// Nothing of the page's ancestors is resident: the texture's fallback colour.
    Fallback = 4,
}

impl VtResidency {
    pub const ALL: [VtResidency; 5] = [
        VtResidency::Resident,
        VtResidency::OneCoarser,
        VtResidency::TwoCoarser,
        VtResidency::Coarser,
        VtResidency::Fallback,
    ];

    /// The class number the shader writes (plus one, so 0 is "no virtual texture").
    pub fn code(self) -> u32 {
        self as u32
    }

    pub fn from_code(code: u32) -> Option<Self> {
        Self::ALL.get(code as usize).copied()
    }

    /// The class of a sample of mip `asked` whose table entry is `word`: the resolved mip's
    /// distance from it, or the fallback for an entry that is not valid.
    pub fn of_entry(word: u32, asked: u8) -> Self {
        match TableEntry::unpack(word) {
            None => VtResidency::Fallback,
            Some(entry) => match entry.mip.saturating_sub(asked) {
                0 => VtResidency::Resident,
                1 => VtResidency::OneCoarser,
                2 => VtResidency::TwoCoarser,
                _ => VtResidency::Coarser,
            },
        }
    }
}

/// The CPU twin of `vt_residency_class` ([`crate::shader::VT_RESIDENCY_WGSL`]): the class of
/// a sample of `table` at `uv` and level of detail `lod`, asking for the finer trilinear level.
pub fn residency_class(
    table: &PageTable,
    address: VtAddress,
    uv: [f32; 2],
    lod: f32,
) -> VtResidency {
    let layout = table.layout();
    let uv = address_uv(address, uv);
    let (mip, _, _) = trilinear_levels(layout, lod);
    let (pw, ph) = layout.pages(mip);
    let (mw, mh) = layout.mip_size(mip);
    let page = layout.page_texels;
    let px = ((uv[0] * mw as f32 / page as f32).floor() as u32).min(pw - 1);
    let py = ((uv[1] * mh as f32 / page as f32).floor() as u32).min(ph - 1);
    VtResidency::of_entry(table.word(mip, px, py), mip)
}
