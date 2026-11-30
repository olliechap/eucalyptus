//! The WGSL side: a texture's parameters and the sampling and feedback functions.
//!
//! The functions take the textures and sampler as arguments, so a consumer binds them where it
//! likes. [`crate::twin`] is the CPU twin of `vt_sample_mip`, `vt_sample_lod` and `vt_lod`.

use crate::cook::srgb_to_linear;
use crate::format::{VtAddress, VtHeader, VtPageFormat};
use crate::layout::VirtualTextureId;
use crate::system::VtSettings;

/// Prepend to a shader that samples virtual textures.
///
/// - `vt_lod(p, ddx, ddy)`: the level of detail of a pixel from its UV derivatives.
/// - `vt_sample_mip(p, table, atlas, samp, uv, mip)`: a bilinear sample of one mip through the
///   page table; a page that is not resident reads its nearest resident ancestor, and nothing
///   resident reads the fallback colour.
/// - `vt_sample_lod(p, table, atlas, samp, uv, lod)`: trilinear, two mips blended.
/// - `vt_footprint(p, ddx, ddy)`: a pixel's footprint (REND-41): the tap axis (the major
///   axis, in texture coordinates), the level of detail from the minor axis and the tap count,
///   up to `p.anisotropy`. At anisotropy 1 it is one tap at `vt_lod`.
/// - `vt_sample_footprint(p, table, atlas, samp, uv, f)`: the average of `f.taps` trilinear
///   samples along the axis, each through the page table for its own uv, so no tap reads
///   another page's slot.
/// - `vt_sample(p, table, atlas, samp, uv, ddx, ddy)`: `vt_sample_footprint` at
///   `vt_footprint`.
/// - `vt_feedback(p, uv, ddx, ddy)`: the two feedback words for the page the finer trilinear
///   level of the footprint falls in, biased by `p.feedback_bias` for a target smaller than
///   the view.
///
/// `table` is the texture's `R32Uint` indirection texture, `atlas` the physical atlas of its
/// page format and `samp` a linear, clamping sampler with no mips.
pub const VT_WGSL: &str = r#"
struct VtParams {
    size: vec2<u32>,
    page_texels: u32,
    border: u32,
    mips: u32,
    vt_index: u32,
    slot_texels: u32,
    slots_per_side: u32,
    atlas_texels: f32,
    lod_bias: f32,
    feedback_bias: f32,
    address: u32,
    fallback: vec4<f32>,
    anisotropy: u32,
};

const VT_ENTRY_VALID: u32 = 16777216u;

fn vt_address(p: VtParams, uv: vec2<f32>) -> vec2<f32> {
    if (p.address == 1u) {
        return uv - floor(uv);
    }
    return clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0));
}

fn vt_mip_size(p: VtParams, m: u32) -> vec2<u32> {
    return max(p.size >> vec2<u32>(m), vec2<u32>(1u));
}

fn vt_pages(p: VtParams, m: u32) -> vec2<u32> {
    let s = vt_mip_size(p, m);
    return (s + vec2<u32>(p.page_texels - 1u)) / p.page_texels;
}

fn vt_page_of(p: VtParams, uv: vec2<f32>, m: u32) -> vec2<u32> {
    let s = vec2<f32>(vt_mip_size(p, m));
    let page = vec2<u32>(floor(uv * s / f32(p.page_texels)));
    return min(page, vt_pages(p, m) - vec2<u32>(1u));
}

fn vt_lod(p: VtParams, ddx: vec2<f32>, ddy: vec2<f32>) -> f32 {
    let s = vec2<f32>(p.size);
    let a = ddx * s;
    let b = ddy * s;
    let rho2 = max(dot(a, a), dot(b, b));
    return 0.5 * log2(max(rho2, 1e-12)) + p.lod_bias;
}

fn vt_sample_mip(
    p: VtParams,
    table: texture_2d<u32>,
    atlas: texture_2d<f32>,
    samp: sampler,
    uv_in: vec2<f32>,
    m: u32,
) -> vec4<f32> {
    let uv = vt_address(p, uv_in);
    let page = vt_page_of(p, uv, m);
    let e = textureLoad(table, vec2<i32>(page), i32(m)).r;
    if ((e & VT_ENTRY_VALID) == 0u) {
        return p.fallback;
    }
    let r = (e >> 16u) & 255u;
    let slot = e & 65535u;
    let rpage = page >> vec2<u32>(r - m);
    let rsize = vec2<f32>(vt_mip_size(p, r));
    let pt = f32(p.page_texels);
    let local = clamp(uv * rsize - vec2<f32>(rpage) * pt, vec2<f32>(0.0), vec2<f32>(pt));
    let origin = vec2<f32>(vec2<u32>(slot % p.slots_per_side, slot / p.slots_per_side) * p.slot_texels);
    let texel = origin + vec2<f32>(f32(p.border)) + local;
    return textureSampleLevel(atlas, samp, texel / p.atlas_texels, 0.0);
}

fn vt_sample_lod(
    p: VtParams,
    table: texture_2d<u32>,
    atlas: texture_2d<f32>,
    samp: sampler,
    uv: vec2<f32>,
    lod: f32,
) -> vec4<f32> {
    let top = f32(p.mips - 1u);
    let l = clamp(lod, 0.0, top);
    let f0 = floor(l);
    let m0 = u32(f0);
    let m1 = u32(min(f0 + 1.0, top));
    let a = vt_sample_mip(p, table, atlas, samp, uv, m0);
    let b = vt_sample_mip(p, table, atlas, samp, uv, m1);
    return mix(a, b, l - f0);
}

struct VtFootprint {
    axis: vec2<f32>,
    lod: f32,
    taps: u32,
};

fn vt_footprint(p: VtParams, ddx: vec2<f32>, ddy: vec2<f32>) -> VtFootprint {
    let s = vec2<f32>(p.size);
    let a = ddx * s;
    let b = ddy * s;
    let la = dot(a, a);
    let lb = dot(b, b);
    let major2 = max(la, lb);
    let area = abs(a.x * b.y - a.y * b.x);
    let n = f32(max(p.anisotropy, 1u));
    let ratio = clamp(major2 / max(area, 1e-30), 1.0, n);
    var f: VtFootprint;
    f.axis = select(ddy, ddx, la >= lb);
    f.lod = vt_lod(p, ddx, ddy) - log2(ratio);
    f.taps = u32(clamp(ceil(ratio - 0.0625), 1.0, n));
    return f;
}

fn vt_sample_footprint(
    p: VtParams,
    table: texture_2d<u32>,
    atlas: texture_2d<f32>,
    samp: sampler,
    uv: vec2<f32>,
    f: VtFootprint,
) -> vec4<f32> {
    if (f.taps <= 1u) {
        return vt_sample_lod(p, table, atlas, samp, uv, f.lod);
    }
    let n = f32(f.taps);
    var sum = vec4<f32>(0.0);
    for (var i = 0u; i < f.taps; i = i + 1u) {
        let t = (f32(i) + 0.5) / n - 0.5;
        sum = sum + vt_sample_lod(p, table, atlas, samp, uv + f.axis * t, f.lod);
    }
    return sum / n;
}

fn vt_sample(
    p: VtParams,
    table: texture_2d<u32>,
    atlas: texture_2d<f32>,
    samp: sampler,
    uv: vec2<f32>,
    ddx: vec2<f32>,
    ddy: vec2<f32>,
) -> vec4<f32> {
    return vt_sample_footprint(p, table, atlas, samp, uv, vt_footprint(p, ddx, ddy));
}

fn vt_feedback(p: VtParams, uv_in: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> vec2<u32> {
    let uv = vt_address(p, uv_in);
    let l = clamp(vt_footprint(p, ddx, ddy).lod + p.feedback_bias, 0.0, f32(p.mips - 1u));
    let m = u32(floor(l));
    let page = vt_page_of(p, uv, m);
    return vec2<u32>(p.vt_index, (m << 28u) | (page.y << 14u) | page.x);
}
"#;

/// Prepend, after [`VT_WGSL`], to a shader that writes feedback into the resolve's feedback
/// buffer instead of a feedback target (REND-39). The buffer is a 32-byte header
/// ([`VtFeedbackHeader`]) and two words per feedback cell, rows in order: the same words, in
/// the same order, as a read of the `Rg32Uint` feedback target.
///
/// - `vt_feedback_slot(h, px)`: the index of the first word pixel `px` writes this frame, or
///   -1. One pixel of each `scale × scale` block writes, the one at `h.phase`; the phase moves
///   through the block from frame to frame ([`crate::resolve_feedback_phase`]), as the
///   feedback pass's sample spot does.
/// - `vt_feedback_lod(p, uv, lod)`: the two words for the page the finer trilinear level of
///   `lod` falls in. The resolve runs at full resolution, so `lod` takes no feedback bias.
///
/// The shader declares the buffer itself (`VtFeedbackBuffer`, `read_write` storage), since a
/// WGSL function cannot take a storage pointer.
pub const VT_FEEDBACK_WGSL: &str = r#"
struct VtFeedbackHeader {
    size: vec2<u32>,
    phase: vec2<u32>,
    scale: u32,
    frame: u32,
    enabled: u32,
    pad: u32,
};

struct VtFeedbackBuffer {
    header: VtFeedbackHeader,
    words: array<u32>,
};

fn vt_feedback_slot(h: VtFeedbackHeader, px: vec2<u32>) -> i32 {
    if (h.enabled == 0u || h.scale == 0u) {
        return -1;
    }
    if (any((px % vec2<u32>(h.scale)) != h.phase)) {
        return -1;
    }
    let cell = px / vec2<u32>(h.scale);
    if (any(cell >= h.size)) {
        return -1;
    }
    return i32((cell.y * h.size.x + cell.x) * 2u);
}

fn vt_feedback_lod(p: VtParams, uv_in: vec2<f32>, lod: f32) -> vec2<u32> {
    let uv = vt_address(p, uv_in);
    let l = clamp(lod, 0.0, f32(p.mips - 1u));
    let m = u32(floor(l));
    let page = vt_page_of(p, uv, m);
    return vec2<u32>(p.vt_index, (m << 28u) | (page.y << 14u) | page.x);
}
"#;

/// Prepend, after [`VT_FEEDBACK_WGSL`], to the `vt_residency` debug variant of a module that
/// samples virtual textures (REND-45). Only that variant has it, so no other module's text, or
/// hash, changes.
///
/// - `vt_residency_class(p, table, uv, lod)`: how many mips coarser than it asks for a sample
///   at `lod` reads: 0 resident, 1 and 2 that many mips coarser, 3 three or more, 4 the
///   fallback colour (no ancestor resident). The mip asked for is the finer trilinear level,
///   the one feedback asks for. [`crate::twin::residency_class`] is its CPU twin.
/// - `vt_residency_slot(h, px)`: the word pixel `px` writes its class plus one into, or -1:
///   one word a pixel after the feedback words, rows `size.x × scale` words long, when the
///   header's eighth word (named `pad` in [`VT_FEEDBACK_WGSL`], [`VtFeedbackHeader::residency`])
///   is not zero.
pub const VT_RESIDENCY_WGSL: &str = r#"
fn vt_residency_class(p: VtParams, table: texture_2d<u32>, uv_in: vec2<f32>, lod: f32) -> u32 {
    let uv = vt_address(p, uv_in);
    let m = u32(floor(clamp(lod, 0.0, f32(p.mips - 1u))));
    let e = textureLoad(table, vec2<i32>(vt_page_of(p, uv, m)), i32(m)).r;
    if ((e & VT_ENTRY_VALID) == 0u) {
        return 4u;
    }
    return min(((e >> 16u) & 255u) - m, 3u);
}

fn vt_residency_slot(h: VtFeedbackHeader, px: vec2<u32>) -> i32 {
    if (h.pad == 0u || h.scale == 0u) {
        return -1;
    }
    let width = h.size.x * h.scale;
    if (px.x >= width || px.y >= h.size.y * h.scale) {
        return -1;
    }
    return i32(h.size.x * h.size.y * 2u + px.y * width + px.x);
}
"#;

/// The header of the resolve's feedback buffer (`VtFeedbackHeader` in [`VT_FEEDBACK_WGSL`]),
/// 32 bytes, and the CPU twin of `vt_feedback_slot`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct VtFeedbackHeader {
    /// Feedback cells across and down: the view's allocation over `scale`, rounded up.
    pub size: [u32; 2],
    /// The pixel of each block that writes this frame.
    pub phase: [u32; 2],
    /// `r.vt.feedback_scale`: a cell is `scale × scale` pixels.
    pub scale: u32,
    /// The frame, low 32 bits: a material with several virtual textures writes one a frame.
    pub frame: u32,
    /// 0 turns every write off.
    pub enabled: u32,
    /// Not 0 while the `vt_residency` debug view is on (REND-45): the buffer then holds a word
    /// a pixel after the feedback words ([`VtFeedbackHeader::residency_bytes`]), which the
    /// debug variants of virtual texture materials write. The header's eighth word, which
    /// [`VT_FEEDBACK_WGSL`] names `pad`.
    pub residency: u32,
}

impl VtFeedbackHeader {
    pub const BYTES: u64 = 32;

    /// The header for `frame` over a view allocated `width × height` pixels.
    pub fn new(width: u32, height: u32, scale: u32, frame: u64) -> Self {
        let scale = scale.max(1);
        Self {
            size: [width.div_ceil(scale).max(1), height.div_ceil(scale).max(1)],
            phase: crate::feedback::resolve_feedback_phase(frame, scale),
            scale,
            frame: frame as u32,
            enabled: 1,
            residency: 0,
        }
    }

    /// The header with the `vt_residency` view's words on or off.
    pub fn with_residency(self, on: bool) -> Self {
        Self {
            residency: u32::from(on),
            ..self
        }
    }

    /// Bytes of residency words after the feedback words: one a pixel of the cells' area,
    /// while [`Self::residency`] is on.
    pub fn residency_bytes(&self) -> u64 {
        if self.residency == 0 {
            return 0;
        }
        let scale = u64::from(self.scale);
        u64::from(self.size[0]) * scale * u64::from(self.size[1]) * scale * 4
    }

    /// The CPU twin of `vt_residency_slot`: the word, counted from the first feedback word,
    /// that pixel `px` writes its residency class plus one into.
    pub fn residency_slot(&self, px: [u32; 2]) -> Option<usize> {
        if self.residency == 0 || self.scale == 0 {
            return None;
        }
        let width = self.size[0] * self.scale;
        if px[0] >= width || px[1] >= self.size[1] * self.scale {
            return None;
        }
        Some((self.size[0] * self.size[1] * 2 + px[1] * width + px[0]) as usize)
    }

    /// Bytes of feedback words after the header: two words a cell.
    pub fn words_bytes(&self) -> u64 {
        u64::from(self.size[0]) * u64::from(self.size[1]) * 8
    }

    pub fn to_bytes(&self) -> [u8; 32] {
        let words = [
            self.size[0],
            self.size[1],
            self.phase[0],
            self.phase[1],
            self.scale,
            self.frame,
            self.enabled,
            self.residency,
        ];
        let mut out = [0u8; 32];
        for (i, w) in words.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    /// The CPU twin of `vt_feedback_slot`: the first word pixel `px` writes this frame.
    pub fn slot(&self, px: [u32; 2]) -> Option<usize> {
        if self.enabled == 0 || self.scale == 0 {
            return None;
        }
        if px[0] % self.scale != self.phase[0] || px[1] % self.scale != self.phase[1] {
            return None;
        }
        let cell = [px[0] / self.scale, px[1] / self.scale];
        if cell[0] >= self.size[0] || cell[1] >= self.size[1] {
            return None;
        }
        Some(((cell[1] * self.size[0] + cell[0]) * 2) as usize)
    }
}

/// The `VtParams` uniform of one texture, 80 bytes (64 before REND-41 added `anisotropy`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct VtParams {
    pub size: [u32; 2],
    pub page_texels: u32,
    pub border: u32,
    pub mips: u32,
    /// The texture's id plus one, as feedback writes it.
    pub vt_index: u32,
    pub slot_texels: u32,
    pub slots_per_side: u32,
    pub atlas_texels: f32,
    pub lod_bias: f32,
    /// `-log2(feedback_scale)`: the feedback target is that much smaller than the view.
    pub feedback_bias: f32,
    pub address: u32,
    /// Linear RGBA.
    pub fallback: [f32; 4],
    /// `r.vt.anisotropy`: the most taps along a footprint's major axis; 1 is trilinear.
    pub anisotropy: u32,
}

impl VtParams {
    pub const BYTES: u64 = 80;

    pub fn new(id: VirtualTextureId, header: &VtHeader, settings: &VtSettings) -> Self {
        let l = header.layout;
        let fallback = std::array::from_fn(|c| {
            if header.format == VtPageFormat::Rgba8Srgb && c < 3 {
                srgb_to_linear(header.fallback[c])
            } else {
                f32::from(header.fallback[c]) / 255.0
            }
        });
        Self {
            size: [l.width, l.height],
            page_texels: l.page_texels,
            border: l.border,
            mips: u32::from(l.mips()),
            vt_index: id.0 + 1,
            slot_texels: settings.slot_texels(),
            slots_per_side: settings.slots_per_side(),
            atlas_texels: settings.atlas_size as f32,
            lod_bias: 0.0,
            feedback_bias: -(settings.feedback_scale.max(1) as f32).log2(),
            address: match header.address {
                VtAddress::Clamp => 0,
                VtAddress::Wrap => 1,
            },
            fallback,
            anisotropy: settings.anisotropy.max(1),
        }
    }

    /// The same parameters with another `r.vt.anisotropy` (REND-41).
    pub fn with_anisotropy(self, anisotropy: u32) -> Self {
        Self {
            anisotropy: anisotropy.max(1),
            ..self
        }
    }

    /// The same parameters for an atlas of `slots_per_side` slots and `side` texels a side
    /// (REND-42: the atlas resizes).
    pub fn with_atlas(self, slots_per_side: u32, side: u32) -> Self {
        Self {
            slots_per_side,
            atlas_texels: side as f32,
            ..self
        }
    }

    pub fn to_bytes(&self) -> [u8; 80] {
        let mut out = [0u8; 80];
        let words: [u32; 17] = [
            self.size[0],
            self.size[1],
            self.page_texels,
            self.border,
            self.mips,
            self.vt_index,
            self.slot_texels,
            self.slots_per_side,
            self.atlas_texels.to_bits(),
            self.lod_bias.to_bits(),
            self.feedback_bias.to_bits(),
            self.address,
            self.fallback[0].to_bits(),
            self.fallback[1].to_bits(),
            self.fallback[2].to_bits(),
            self.fallback[3].to_bits(),
            self.anisotropy,
        ];
        for (i, w) in words.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        out
    }
}
