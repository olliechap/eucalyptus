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
/// - `vt_sample(p, table, atlas, samp, uv, ddx, ddy)`: `vt_sample_lod` at `vt_lod`.
/// - `vt_feedback(p, uv, ddx, ddy)`: the two feedback words for the page the finer trilinear
///   level falls in, biased by `p.feedback_bias` for a target smaller than the view.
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

fn vt_sample(
    p: VtParams,
    table: texture_2d<u32>,
    atlas: texture_2d<f32>,
    samp: sampler,
    uv: vec2<f32>,
    ddx: vec2<f32>,
    ddy: vec2<f32>,
) -> vec4<f32> {
    return vt_sample_lod(p, table, atlas, samp, uv, vt_lod(p, ddx, ddy));
}

fn vt_feedback(p: VtParams, uv_in: vec2<f32>, ddx: vec2<f32>, ddy: vec2<f32>) -> vec2<u32> {
    let uv = vt_address(p, uv_in);
    let l = clamp(vt_lod(p, ddx, ddy) + p.feedback_bias, 0.0, f32(p.mips - 1u));
    let m = u32(floor(l));
    let page = vt_page_of(p, uv, m);
    return vec2<u32>(p.vt_index, (m << 28u) | (page.y << 14u) | page.x);
}
"#;

/// The `VtParams` uniform of one texture, 64 bytes.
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
}

impl VtParams {
    pub const BYTES: u64 = 64;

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
        }
    }

    pub fn to_bytes(&self) -> [u8; 64] {
        let mut out = [0u8; 64];
        let words: [u32; 16] = [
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
        ];
        for (i, w) in words.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        out
    }
}
