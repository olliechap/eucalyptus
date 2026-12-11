//! The CPU twin of the sampling function in [`crate::VT_WGSL`], and a CPU copy of the atlas for
//! it to read. Tests compare the GPU against it, and check misses against the reference
//! texture with it.

use crate::cook::srgb_to_linear;
use euc_asset_format::f16_to_f32;

use crate::format::{decode_page, VtAddress, VtPageFormat};
use crate::layout::{VirtualTextureId, VtLayout};
use crate::system::{VirtualTextureSystem, VtFrame, VtSettings};
use crate::table::{PageTable, TableEntry};

/// A CPU copy of the physical atlas, filled from each frame's uploads. It holds texels of
/// `format.uncompressed()` and decodes block pages as they land ([`decode_page`]), so it
/// samples what the GPU samples from a block atlas, and what a device without BC holds.
#[derive(Clone, Debug)]
pub struct CpuAtlas {
    pub side: u32,
    pub slot_texels: u32,
    pub slots_per_side: u32,
    /// The page format of the uploads.
    pub format: VtPageFormat,
    /// Texels of `format.uncompressed()`, rows in order.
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
            texels: vec![0; side as usize * side as usize * format.texel_bytes()],
        }
    }

    /// Writes a frame's uploads into their slots, after resizing as the frame does: the
    /// twin of [`crate::VtGpu::resize`]. A block page is decoded first; a page of the wrong
    /// length (which the system never places) is skipped.
    pub fn apply(&mut self, frame: &VtFrame) {
        let s = self.slot_texels as usize;
        let tb = self.format.texel_bytes();
        if let Some(r) = &frame.resize {
            let mut texels = vec![0u8; r.side as usize * r.side as usize * tb];
            for &(from, to) in &r.moves {
                let (fx, fy) = slot_origin(from, self.slots_per_side, self.slot_texels);
                let (tx, ty) = slot_origin(to, r.slots_per_side, self.slot_texels);
                for row in 0..s {
                    let src = ((fy as usize + row) * self.side as usize + fx as usize) * tb;
                    let dst = ((ty as usize + row) * r.side as usize + tx as usize) * tb;
                    texels[dst..dst + s * tb].copy_from_slice(&self.texels[src..src + s * tb]);
                }
            }
            self.texels = texels;
            self.side = r.side;
            self.slots_per_side = r.slots_per_side;
        }
        for upload in &frame.uploads {
            let Ok(page) = decode_page(self.format, self.slot_texels, &upload.bytes) else {
                continue;
            };
            let (sx, sy) = slot_origin(upload.slot, self.slots_per_side, self.slot_texels);
            for row in 0..s {
                let dst = ((sy as usize + row) * self.side as usize + sx as usize) * tb;
                self.texels[dst..dst + s * tb]
                    .copy_from_slice(&page[row * s * tb..(row + 1) * s * tb]);
            }
        }
    }

    /// One texel as linear floats, clamped to the atlas.
    fn texel(&self, x: i64, y: i64) -> [f32; 4] {
        let tb = self.format.texel_bytes();
        let x = x.clamp(0, i64::from(self.side) - 1) as usize;
        let y = y.clamp(0, i64::from(self.side) - 1) as usize;
        let at = (y * self.side as usize + x) * tb;
        decode(self.format.uncompressed(), &self.texels[at..at + tb])
    }

    /// A bilinear sample at `(x, y)` in texels (texel centres at `.5`), clamped to the atlas,
    /// as a linear sampler takes it.
    pub fn bilinear(&self, x: f32, y: f32) -> [f32; 4] {
        bilinear_with(x, y, |x, y| self.texel(x, y))
    }
}

/// A texel of an uncompressed format (`t` holds its [`VtPageFormat::texel_bytes`]) as linear
/// floats: RGBA16F's halves as they are, RGB9E5 by its shared exponent with alpha 1, sRGB
/// colour through the cook's table.
pub fn decode(format: VtPageFormat, t: &[u8]) -> [f32; 4] {
    if format == VtPageFormat::Rgba16Float {
        return std::array::from_fn(|c| f16_to_f32(u16::from_le_bytes([t[c * 2], t[c * 2 + 1]])));
    }
    if format == VtPageFormat::Rgb9e5Ufloat {
        let [r, g, b] =
            euc_asset_format::etc::rgb9e5_decode(u32::from_le_bytes([t[0], t[1], t[2], t[3]]));
        return [r, g, b, 1.0];
    }
    let mut out = [0.0; 4];
    for c in 0..4 {
        out[c] = if format.is_srgb() && c < 3 {
            srgb_to_linear(t[c])
        } else {
            f32::from(t[c]) / 255.0
        };
    }
    out
}

/// A header's fallback (the top mip's mean) as linear floats: four halves for every HDR format,
/// RGB9E5 included, else four bytes of the format a device without BC holds.
pub fn decode_fallback(header: &euc_asset_format::vt::VtHeader) -> [f32; 4] {
    let format = if header.format.is_hdr() {
        VtPageFormat::Rgba16Float
    } else {
        header.format.uncompressed()
    };
    decode(format, &header.fallback)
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
        return decode_fallback(header);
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

/// A pixel's footprint on a texture (REND-41): the twin of `VtFootprint` and `vt_footprint`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Footprint {
    /// The major axis in texture coordinates: the derivative the taps are spread along.
    pub axis: [f32; 2],
    /// The level of detail, from the minor axis.
    pub lod: f32,
    /// Taps along the axis, 1 to the anisotropy.
    pub taps: u32,
}

/// The footprint of a pixel whose texture coordinate changes by `ddx` and `ddy` to its
/// neighbours, under `anisotropy` (`r.vt.anisotropy`): the twin of `vt_footprint`.
///
/// The major axis is the longer derivative in texels; the width across it is the
/// parallelogram's area over its length. Their ratio, clamped to `1..=anisotropy`, lowers the
/// level from [`lod_from_derivatives`] by its log and sets the taps (one a texel of that level,
/// with a sixteenth of slack). At anisotropy 1 it is one tap at [`lod_from_derivatives`].
pub fn footprint(
    layout: &VtLayout,
    ddx: [f32; 2],
    ddy: [f32; 2],
    bias: f32,
    anisotropy: u32,
) -> Footprint {
    let (w, h) = (layout.width as f32, layout.height as f32);
    let a = [ddx[0] * w, ddx[1] * h];
    let b = [ddy[0] * w, ddy[1] * h];
    let la = a[0] * a[0] + a[1] * a[1];
    let lb = b[0] * b[0] + b[1] * b[1];
    let major2 = la.max(lb);
    let area = (a[0] * b[1] - a[1] * b[0]).abs();
    let n = anisotropy.max(1) as f32;
    let ratio = (major2 / area.max(1e-30)).clamp(1.0, n);
    Footprint {
        axis: if la >= lb { ddx } else { ddy },
        lod: lod_from_derivatives(layout, ddx, ddy, bias) - ratio.log2(),
        taps: (ratio - 0.0625).ceil().clamp(1.0, n) as u32,
    }
}

/// The average of a footprint's trilinear taps at `uv`: the twin of `vt_sample_footprint`.
/// Each tap goes through the page table for its own uv.
pub fn sample_footprint(
    system: &VirtualTextureSystem,
    atlas: &CpuAtlas,
    id: VirtualTextureId,
    uv: [f32; 2],
    f: &Footprint,
) -> [f32; 4] {
    if f.taps <= 1 {
        return sample_lod(system, atlas, id, uv, f.lod);
    }
    let mut sum = [0.0f32; 4];
    for_each_tap(uv, f, |tap| {
        let s = sample_lod(system, atlas, id, tap, f.lod);
        for c in 0..4 {
            sum[c] += s[c];
        }
    });
    let n = f.taps as f32;
    sum.map(|v| v / n)
}

/// Calls `tap` with the uv of each of a footprint's taps, in order.
pub fn for_each_tap(uv: [f32; 2], f: &Footprint, mut tap: impl FnMut([f32; 2])) {
    let n = f.taps.max(1) as f32;
    for i in 0..f.taps.max(1) {
        let t = (i as f32 + 0.5) / n - 0.5;
        tap([uv[0] + f.axis[0] * t, uv[1] + f.axis[1] * t]);
    }
}

/// An anisotropic sample at derivatives `ddx` and `ddy`: the twin of `vt_sample`.
pub fn sample_grad(
    system: &VirtualTextureSystem,
    atlas: &CpuAtlas,
    id: VirtualTextureId,
    uv: [f32; 2],
    ddx: [f32; 2],
    ddy: [f32; 2],
    anisotropy: u32,
) -> [f32; 4] {
    let Some(layout) = system.layout(id) else {
        return [0.0; 4];
    };
    let f = footprint(&layout, ddx, ddy, 0.0, anisotropy);
    sample_footprint(system, atlas, id, uv, &f)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader::VtFeedbackHeader;

    /// A 1024² texture of 128-texel pages: mips 0 to 3 (8, 4, 2 and 1 pages a side).
    fn table() -> PageTable {
        PageTable::new(VtLayout::new(1024, 1024, 128, 4).unwrap())
    }

    fn layout() -> VtLayout {
        VtLayout::new(1024, 1024, 128, 4).unwrap()
    }

    #[test]
    fn footprint_of_a_round_pixel_is_trilinear() {
        let l = layout();
        for (ddx, ddy) in [
            ([1.0 / 1024.0, 0.0], [0.0, 1.0 / 1024.0]),
            ([4.0 / 1024.0, 0.0], [0.0, 4.0 / 1024.0]),
            ([3.0 / 1024.0, 3.0 / 1024.0], [-3.0 / 1024.0, 3.0 / 1024.0]),
        ] {
            for n in [1, 8, 16] {
                let f = footprint(&l, ddx, ddy, 0.0, n);
                assert_eq!(f.taps, 1, "{ddx:?} {ddy:?} {n}");
                assert_eq!(f.lod, lod_from_derivatives(&l, ddx, ddy, 0.0));
            }
        }
    }

    #[test]
    fn footprint_of_a_grazing_pixel() {
        let l = layout();
        // One texel across, eight along v: 8:1.
        let (ddx, ddy) = ([1.0 / 1024.0, 0.0], [0.0, 8.0 / 1024.0]);
        let f = footprint(&l, ddx, ddy, 0.0, 16);
        assert_eq!(f.taps, 8);
        assert_eq!(f.axis, ddy);
        assert!(f.lod.abs() < 1e-6, "the minor axis is one texel: {}", f.lod);
        // Capped at 4: the level rises by log2(8/4) = 1 and four taps cover the axis.
        let f = footprint(&l, ddx, ddy, 0.0, 4);
        assert_eq!(f.taps, 4);
        assert!((f.lod - 1.0).abs() < 1e-6);
        // Anisotropy 1 is the major axis's level: 3.
        let f = footprint(&l, ddx, ddy, 0.0, 1);
        assert_eq!(f.taps, 1);
        assert_eq!(f.lod, lod_from_derivatives(&l, ddx, ddy, 0.0));
        assert!((f.lod - 3.0).abs() < 1e-6);
        // A ratio a hair over an integer does not take another tap; a ratio past the slack does.
        let f = footprint(&l, [1.0 / 1024.0, 0.0], [0.0, 3.03 / 1024.0], 0.0, 16);
        assert_eq!(f.taps, 3);
        let f = footprint(&l, [1.0 / 1024.0, 0.0], [0.0, 3.2 / 1024.0], 0.0, 16);
        assert_eq!(f.taps, 4);
        // The axis is whichever derivative is longer.
        let f = footprint(&l, [6.0 / 1024.0, 0.0], [0.0, 2.0 / 1024.0], 0.0, 16);
        assert_eq!((f.taps, f.axis), (3, [6.0 / 1024.0, 0.0]));
        // A degenerate footprint (a line) takes the cap.
        let f = footprint(&l, [4.0 / 1024.0, 0.0], [8.0 / 1024.0, 0.0], 0.0, 8);
        assert_eq!(f.taps, 8);
        assert!((f.lod - 0.0).abs() < 1e-6);
    }

    #[test]
    fn a_sheared_footprint_uses_its_width() {
        let l = layout();
        // Both derivatives are 8 texels long but nearly parallel: the parallelogram is a thin
        // sliver 8 long and 1 wide, which the shorter derivative alone would call round.
        let a = [8.0f32, 0.0];
        let b = [(64.0f32 - 1.0).sqrt(), 1.0];
        let f = footprint(
            &l,
            [a[0] / 1024.0, a[1] / 1024.0],
            [b[0] / 1024.0, b[1] / 1024.0],
            0.0,
            16,
        );
        assert_eq!(f.taps, 8);
        assert!(f.lod.abs() < 1e-3, "{}", f.lod);
    }

    #[test]
    fn taps_are_spread_evenly_across_the_axis() {
        let f = Footprint {
            axis: [0.0, 0.4],
            lod: 0.0,
            taps: 4,
        };
        let mut got = Vec::new();
        for_each_tap([0.5, 0.5], &f, |uv| got.push(uv));
        let want = [0.35, 0.45, 0.55, 0.65];
        assert_eq!(got.len(), 4);
        for (g, w) in got.iter().zip(want) {
            assert!(
                (g[0] - 0.5).abs() < 1e-6 && (g[1] - w).abs() < 1e-6,
                "{got:?}"
            );
        }
    }

    #[test]
    fn residency_classes_count_mips_from_the_one_asked_for() {
        let mut t = table();
        // Nothing resident: every sample is the fallback colour.
        assert_eq!(
            residency_class(&t, VtAddress::Clamp, [0.1, 0.1], 0.0),
            VtResidency::Fallback
        );
        // The top mip only: mip 3 is resident, mip 2 one coarser, 1 two, 0 three or more.
        t.set(3, 0, 0, Some(0));
        let at = |t: &PageTable, lod| residency_class(t, VtAddress::Clamp, [0.1, 0.1], lod);
        assert_eq!(at(&t, 3.0), VtResidency::Resident);
        assert_eq!(at(&t, 2.9), VtResidency::OneCoarser);
        assert_eq!(at(&t, 1.0), VtResidency::TwoCoarser);
        assert_eq!(at(&t, 0.0), VtResidency::Coarser);
        assert_eq!(at(&t, -4.0), VtResidency::Coarser);
        assert_eq!(at(&t, 9.0), VtResidency::Resident);
        // A mip 1 page makes its quarter of mip 0 one coarser and itself resident; the rest of
        // mip 0 is still three coarser.
        t.set(1, 0, 0, Some(1));
        assert_eq!(at(&t, 0.0), VtResidency::OneCoarser);
        assert_eq!(at(&t, 1.5), VtResidency::Resident);
        assert_eq!(
            residency_class(&t, VtAddress::Clamp, [0.9, 0.9], 0.0),
            VtResidency::Coarser
        );
        // Wrapping brings 1.1 back to 0.1.
        assert_eq!(
            residency_class(&t, VtAddress::Wrap, [1.1, 1.1], 0.0),
            VtResidency::OneCoarser
        );
        // The class of an entry, as the shader computes it.
        for class in VtResidency::ALL {
            assert_eq!(VtResidency::from_code(class.code()), Some(class));
        }
        assert_eq!(VtResidency::from_code(5), None);
        assert_eq!(
            VtResidency::of_entry(crate::pack_entry(7, 6), 1),
            VtResidency::Coarser
        );
        assert_eq!(VtResidency::of_entry(0, 1), VtResidency::Fallback);
    }

    #[test]
    fn residency_words_follow_the_feedback_words_one_a_pixel() {
        let header = VtFeedbackHeader::new(100, 50, 4, 7);
        assert_eq!(header.residency_bytes(), 0);
        assert_eq!(header.residency_slot([0, 0]), None);
        let on = header.with_residency(true);
        assert_eq!(on.to_bytes()[28..32], 1u32.to_le_bytes());
        assert_eq!(header.to_bytes()[28..32], 0u32.to_le_bytes());
        // 25 × 13 cells of 4 × 4 pixels: 100 × 52 words after 650 feedback words.
        assert_eq!(on.residency_bytes(), 100 * 52 * 4);
        assert_eq!(on.residency_slot([0, 0]), Some(25 * 13 * 2));
        assert_eq!(
            on.residency_slot([99, 51]),
            Some(25 * 13 * 2 + 51 * 100 + 99)
        );
        assert_eq!(on.residency_slot([100, 0]), None);
        assert_eq!(on.residency_slot([0, 52]), None);
        // The pixel the entry names when it names none.
        assert_eq!(on.residency_slot([u32::MAX, u32::MAX]), None);
    }
}
