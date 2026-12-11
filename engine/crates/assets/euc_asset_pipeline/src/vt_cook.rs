//! The virtual-texture cook (REND-04, REND-40; moved here from `euc_renderer_vt` by APIPE-43): a
//! texture cut into pages with borders, every mip, as an `MVTX` file.
//!
//! Mips are 2 × 2 box filters. sRGB colour is averaged in linear light through a fixed
//! 16-bit table and rounded back to the nearest sRGB code, all in integers, so a cook gives the
//! same bytes on every machine; HDR mips average halves in f32 in a fixed order and round back
//! to halves. Mips are filtered in bands of rows and pages are cut, and encoded to a block
//! format (REND-40), one job a page, each into its own place, so the bytes do not depend on the
//! worker count either.

use std::sync::{Mutex, OnceLock};

use euc_asset_format::vt::{
    VtAddress, VtFormatError, VtHeader, VtIndex, VtLayout, VtPageFormat, SRGB_TO_LINEAR16,
    VT_BORDER,
};
use euc_asset_format::{f16_to_f32, f32_to_f16};
use std::path::Path;

use euc_asset_db::{AssetId, ImporterMeta};
use euc_kernel::JobSystem;
use euc_reflect::settings::{SettingValue, Values};

use crate::bc7::{bc7_encode_block_with, Bc7Quality};
use crate::etc2::{eac11_encode_block, eac_encode_block, etc2_rgb_encode_block};
use crate::ir::{Pixels, TextureIr};
use crate::texture::{bc4_encode_block, bc6h_encode_block, Compression};
use crate::{AssetError, TextureUsage};
use euc_asset_format::etc::rgb9e5_encode;

/// How to cook a virtual texture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VtCookDesc {
    /// Texels a page side, before its border: `r.vt.page_size`.
    pub page_texels: u32,
    pub format: VtPageFormat,
    pub address: VtAddress,
    /// How hard the BC7 encoder searches (the texture cook's `cook.bc7_quality`); read only
    /// for the BC7 formats.
    pub bc7_quality: Bc7Quality,
}

impl Default for VtCookDesc {
    fn default() -> Self {
        Self {
            page_texels: 128,
            format: VtPageFormat::Rgba8Srgb,
            address: VtAddress::Clamp,
            bc7_quality: Bc7Quality::Balanced,
        }
    }
}

/// The sRGB code nearest to a linear value on the 16-bit scale; a tie goes to the lower code.
fn linear16_to_srgb(value: u32) -> u8 {
    let at = SRGB_TO_LINEAR16.partition_point(|&v| u32::from(v) < value);
    if at == 0 {
        return 0;
    }
    if at == 256 {
        return 255;
    }
    let above = u32::from(SRGB_TO_LINEAR16[at]) - value;
    let below = value - u32::from(SRGB_TO_LINEAR16[at - 1]);
    if below <= above {
        (at - 1) as u8
    } else {
        at as u8
    }
}

/// The mean of four texels; sRGB colour in linear light.
fn average(srgb: bool, t: [[u8; 4]; 4]) -> [u8; 4] {
    let mut out = [0u8; 4];
    for c in 0..4 {
        out[c] = if srgb && c < 3 {
            let sum: u32 = t
                .iter()
                .map(|p| u32::from(SRGB_TO_LINEAR16[usize::from(p[c])]))
                .sum();
            linear16_to_srgb((sum + 2) / 4)
        } else {
            let sum: u32 = t.iter().map(|p| u32::from(p[c])).sum();
            ((sum + 2) / 4) as u8
        };
    }
    out
}

/// The mean of four half-float texels, in f32 in a fixed order, rounded back to halves.
fn average_hdr(t: [[u16; 4]; 4]) -> [u16; 4] {
    std::array::from_fn(|c| {
        let [a, b, d, e] = t.map(|p| f16_to_f32(p[c]));
        f32_to_f16(((a + b) + (d + e)) * 0.25)
    })
}

/// Rows of a mip filtered in one job.
const BAND_ROWS: usize = 32;

/// The next mip down of a `w` × `h` image.
fn half<T: Copy + Send + Sync>(
    jobs: &JobSystem,
    src: &[T],
    w: u32,
    h: u32,
    mean: &(impl Fn([T; 4]) -> T + Sync),
) -> Vec<T> {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let (w, nw) = (w as usize, nw as usize);
    let bands: Vec<OnceLock<Vec<T>>> = (0..(nh as usize).div_ceil(BAND_ROWS))
        .map(|_| OnceLock::new())
        .collect();
    jobs.parallel_for(0..bands.len(), 1, |band| {
        let rows = band * BAND_ROWS..((band + 1) * BAND_ROWS).min(nh as usize);
        let mut out = Vec::with_capacity(rows.len() * nw);
        for y in rows {
            let y0 = (2 * y).min(h as usize - 1);
            let y1 = (2 * y + 1).min(h as usize - 1);
            for x in 0..nw {
                let x0 = (2 * x).min(w - 1);
                let x1 = (2 * x + 1).min(w - 1);
                let at = |x: usize, y: usize| src[y * w + x];
                out.push(mean([at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1)]));
            }
        }
        if bands[band].set(out).is_err() {
            unreachable!("each band is filtered once");
        }
    });
    bands
        .into_iter()
        .flat_map(|band| band.into_inner().expect("every band was filtered"))
        .collect()
}

/// Every mip of `top` and the one-texel mean of the last.
fn mips<T: Copy + Send + Sync>(
    jobs: &JobSystem,
    layout: &VtLayout,
    top: Vec<T>,
    mean: &(impl Fn([T; 4]) -> T + Sync),
) -> (Vec<Vec<T>>, T) {
    let mut mips = vec![top];
    for m in 1..layout.mips() {
        let (w, h) = layout.mip_size(m - 1);
        let next = half(jobs, &mips[m as usize - 1], w, h, mean);
        mips.push(next);
    }
    let (mut w, mut h) = layout.mip_size(layout.top_mip());
    let mut last = mips.last().expect("at least one mip").clone();
    while w > 1 || h > 1 {
        last = half(jobs, &last, w, h, mean);
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
    }
    (mips, last[0])
}

/// The 16 texels of the 4 × 4 block at `(bx, by)` (in blocks) of a `side`-wide image.
fn block<T: Copy>(texels: &[T], side: usize, bx: usize, by: usize) -> [T; 16] {
    std::array::from_fn(|i| texels[(by * 4 + i / 4) * side + bx * 4 + i % 4])
}

/// The header, index and pages: each page cut from its mip with its border by its own job,
/// then written by `encode` (its slot's texels, rows in order) into its own place.
fn assemble<T: Copy + Default + Send + Sync>(
    layout: VtLayout,
    desc: &VtCookDesc,
    mips: &[Vec<T>],
    fallback: [u8; 8],
    jobs: &JobSystem,
    encode: &(impl Fn(&[T], &mut [u8]) + Sync),
) -> Vec<u8> {
    let page_bytes = desc.format.page_bytes(layout.slot_texels());
    let count = layout.page_count() as usize;
    let prefix = VtIndex::HEADER_BYTES as u64 + count as u64 * 12;
    let total_bytes = prefix + (count * page_bytes) as u64;
    let header = VtHeader {
        layout,
        format: desc.format,
        address: desc.address,
        fallback,
        total_bytes,
    };
    let ranges: Vec<(u64, u32)> = (0..count)
        .map(|i| (prefix + (i * page_bytes) as u64, page_bytes as u32))
        .collect();
    let mut out = VtIndex::from_parts(header, ranges).encode();
    debug_assert_eq!(out.len() as u64, prefix);

    let mut pages = vec![0u8; count * page_bytes];
    let mut keys = Vec::with_capacity(count);
    for m in 0..layout.mips() {
        let (px, py) = layout.pages(m);
        for y in 0..py {
            for x in 0..px {
                keys.push((m, x, y));
            }
        }
    }
    let slots: Vec<Mutex<&mut [u8]>> = pages.chunks_exact_mut(page_bytes).map(Mutex::new).collect();
    let side = layout.slot_texels() as usize;
    let border = i64::from(layout.border);
    let page = i64::from(layout.page_texels);
    jobs.parallel_for(0..count, 4, |i| {
        let (m, x, y) = keys[i];
        let (w, h) = layout.mip_size(m);
        let src = &mips[m as usize];
        let mut texels = vec![T::default(); side * side];
        for j in 0..side {
            let sy = desc
                .address
                .apply(i64::from(y) * page + j as i64 - border, h) as usize;
            for k in 0..side {
                let sx = desc
                    .address
                    .apply(i64::from(x) * page + k as i64 - border, w)
                    as usize;
                texels[j * side + k] = src[sy * w as usize + sx];
            }
        }
        let mut slot = slots[i].lock().unwrap_or_else(|p| p.into_inner());
        encode(&texels, &mut slot);
    });
    drop(slots);
    out.extend_from_slice(&pages);
    debug_assert_eq!(out.len() as u64, total_bytes);
    out
}

/// Cooks `rgba` (`width` × `height` RGBA8 texels, rows in order) into an `MVTX` file of
/// `desc.format`: RGBA8, BC7 (from the RGBA8 pages, at `desc.bc7_quality`), BC5 (from their
/// red and green), ETC2 RGBA8 or EAC RG11 (APIPE-50c). HDR formats take
/// [`cook_virtual_texture_hdr`].
pub fn cook_virtual_texture(
    width: u32,
    height: u32,
    rgba: &[u8],
    desc: &VtCookDesc,
    jobs: &JobSystem,
) -> Result<Vec<u8>, VtFormatError> {
    if desc.format.is_hdr() {
        return Err(VtFormatError::Layout(format!(
            "{:?} pages cook from half floats: cook_virtual_texture_hdr",
            desc.format
        )));
    }
    let layout = VtLayout::new(width, height, desc.page_texels, VT_BORDER)?;
    let expected = width as usize * height as usize * 4;
    if rgba.len() != expected {
        return Err(VtFormatError::Layout(format!(
            "{width}x{height} needs {expected} bytes of RGBA8, got {}",
            rgba.len()
        )));
    }
    let srgb = desc.format.is_srgb();
    let top: Vec<[u8; 4]> = rgba.as_chunks::<4>().0.to_vec();
    let (mips, mean) = mips(jobs, &layout, top, &|t| average(srgb, t));
    let mut fallback = [0u8; 8];
    fallback[..4].copy_from_slice(&mean);
    if matches!(
        desc.format,
        VtPageFormat::Bc5Unorm | VtPageFormat::EacRg11Unorm
    ) {
        fallback[2..4].copy_from_slice(&[0, 255]);
    }
    let side = layout.slot_texels() as usize;
    let (format, quality) = (desc.format, desc.bc7_quality);
    Ok(assemble(
        layout,
        desc,
        &mips,
        fallback,
        jobs,
        &|texels, out| match format {
            VtPageFormat::Bc7Unorm | VtPageFormat::Bc7Srgb => {
                for (b, dst) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
                    let t = block(texels, side, b % (side / 4), b / (side / 4));
                    *dst = bc7_encode_block_with(&t, quality);
                }
            }
            VtPageFormat::Bc5Unorm => {
                for (b, dst) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
                    let t = block(texels, side, b % (side / 4), b / (side / 4));
                    dst[..8].copy_from_slice(&bc4_encode_block(&t.map(|p| p[0])));
                    dst[8..].copy_from_slice(&bc4_encode_block(&t.map(|p| p[1])));
                }
            }
            VtPageFormat::Etc2Rgba8Unorm | VtPageFormat::Etc2Rgba8Srgb => {
                for (b, dst) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
                    let t = block(texels, side, b % (side / 4), b / (side / 4));
                    dst[..8].copy_from_slice(&eac_encode_block(&t.map(|p| p[3])));
                    dst[8..].copy_from_slice(&etc2_rgb_encode_block(&t));
                }
            }
            VtPageFormat::EacRg11Unorm => {
                // Eleven bits from eight, as the texture cook's 8-bit sources.
                let to11 = |v: u8| ((u32::from(v) * 2047 + 127) / 255) as u16;
                for (b, dst) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
                    let t = block(texels, side, b % (side / 4), b / (side / 4));
                    dst[..8].copy_from_slice(&eac11_encode_block(&t.map(|p| to11(p[0]))));
                    dst[8..].copy_from_slice(&eac11_encode_block(&t.map(|p| to11(p[1]))));
                }
            }
            _ => {
                for (dst, t) in out.as_chunks_mut::<4>().0.iter_mut().zip(texels) {
                    *dst = *t;
                }
            }
        },
    ))
}

/// Cooks `rgba` (`width` × `height` RGBA16F texels as half-float bit patterns, rows in order)
/// into an `MVTX` file of RGBA16F, BC6H (REND-40) or RGB9E5 (APIPE-50c). BC6H holds no alpha and no negative
/// values: alpha samples as 1, and negative and NaN values become 0, as in the texture cook.
pub fn cook_virtual_texture_hdr(
    width: u32,
    height: u32,
    rgba: &[u16],
    desc: &VtCookDesc,
    jobs: &JobSystem,
) -> Result<Vec<u8>, VtFormatError> {
    if !desc.format.is_hdr() {
        return Err(VtFormatError::Layout(format!(
            "{:?} pages cook from RGBA8: cook_virtual_texture",
            desc.format
        )));
    }
    let layout = VtLayout::new(width, height, desc.page_texels, VT_BORDER)?;
    let expected = width as usize * height as usize * 4;
    if rgba.len() != expected {
        return Err(VtFormatError::Layout(format!(
            "{width}x{height} needs {expected} halves of RGBA16F, got {}",
            rgba.len()
        )));
    }
    let top: Vec<[u16; 4]> = rgba.as_chunks::<4>().0.to_vec();
    let (mips, mut mean) = mips(jobs, &layout, top, &average_hdr);
    let format = desc.format;
    if matches!(
        format,
        VtPageFormat::Bc6hUfloat | VtPageFormat::Rgb9e5Ufloat
    ) {
        // What BC6H and RGB9E5 can hold: no negative or NaN value (they encode as 0), and
        // alpha 1.
        for c in &mut mean[..3] {
            let v = f16_to_f32(*c);
            if v.is_nan() || v < 0.0 {
                *c = 0;
            }
        }
        mean[3] = 0x3c00;
    }
    let mut fallback = [0u8; 8];
    for (c, v) in mean.iter().enumerate() {
        fallback[c * 2..c * 2 + 2].copy_from_slice(&v.to_le_bytes());
    }
    let side = layout.slot_texels() as usize;
    Ok(assemble(
        layout,
        desc,
        &mips,
        fallback,
        jobs,
        &|texels, out| {
            if format == VtPageFormat::Bc6hUfloat {
                for (b, dst) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
                    let t = block(texels, side, b % (side / 4), b / (side / 4));
                    *dst = bc6h_encode_block(&t.map(|p| [0, 1, 2].map(|c| f16_to_f32(p[c]))));
                }
            } else if format == VtPageFormat::Rgb9e5Ufloat {
                for (dst, t) in out.as_chunks_mut::<4>().0.iter_mut().zip(texels) {
                    let rgb = [0, 1, 2].map(|c| f16_to_f32(t[c]));
                    *dst = rgb9e5_encode(rgb).to_le_bytes();
                }
            } else {
                for (dst, t) in out.as_chunks_mut::<8>().0.iter_mut().zip(texels) {
                    for c in 0..4 {
                        dst[c * 2..c * 2 + 2].copy_from_slice(&t[c].to_le_bytes());
                    }
                }
            }
        },
    ))
}

// ---------------------------------------------------------------------------------------------
// The processor (APIPE-43): a texture asset marked virtual cooks to `MVTX` pages.

/// The virtual-texture processor's version. It is in the key of every virtual texture beside
/// the texture processor's version (which moves when an encoder's bytes do) and `MVTX`'s.
pub const VT_COOK_VERSION: u32 = 1;

/// The sub-asset path of a virtual texture's pages under its texture.
pub const VIRTUAL_TEXTURE_SUB_PATH: &str = "virtual";

/// The `.meta` importer setting that marks a texture virtual: `virtual: true`.
pub const VIRTUAL_SETTING: &str = "virtual";

/// The `.meta` importer setting for a virtual texture's border: `"clamp"` (the default) or
/// `"wrap"` for a tiling texture.
pub const VIRTUAL_ADDRESS_SETTING: &str = "virtual_address";

/// The asset id of the pages of the texture `texture`: its sub-asset at
/// [`VIRTUAL_TEXTURE_SUB_PATH`], whatever the project's sub-asset policy.
pub fn virtual_texture_id(texture: AssetId) -> AssetId {
    AssetId::derive(texture, VIRTUAL_TEXTURE_SUB_PATH)
}

/// Whether the importer settings mark a texture virtual, and with which border: `None` when
/// they do not. A `virtual` that is not a boolean, or a `virtual_address` that is not `"clamp"`
/// or `"wrap"`, is refused, as an unknown `usage` is (APIPE-35).
pub fn virtual_address(importer: Option<&ImporterMeta>) -> Result<Option<VtAddress>, AssetError> {
    let Some(importer) = importer else {
        return Ok(None);
    };
    let on = match importer.settings.get(VIRTUAL_SETTING) {
        None => false,
        Some(SettingValue::Bool(on)) => *on,
        Some(other) => {
            return Err(AssetError::Format(format!(
                "{VIRTUAL_SETTING} {other:?} is not true or false"
            )))
        }
    };
    let address = match importer.settings.get(VIRTUAL_ADDRESS_SETTING) {
        None => VtAddress::Clamp,
        Some(value) => match value.as_str() {
            Some("clamp") => VtAddress::Clamp,
            Some("wrap") => VtAddress::Wrap,
            _ => {
                return Err(AssetError::Format(format!(
                    "{VIRTUAL_ADDRESS_SETTING} {value:?} is not clamp or wrap"
                )))
            }
        },
    };
    Ok(on.then_some(address))
}

/// The page format a texture cooks to: colour to BC7 sRGB, linear to BC7, normal maps to BC5,
/// HDR to BC6H when BC6H holds it (`bc6h_safe`: no alpha below 1, no negative value, not a
/// normal map) and RGBA16F otherwise. An `Etc2` target (APIPE-50c) cooks colour to ETC2 RGBA8
/// sRGB, linear to ETC2 RGBA8, normal maps to EAC RG11 and HDR that BC6H would hold to RGB9E5.
/// ETC2 pages are RGBA8 with EAC alpha even when opaque, so every block page is 16 bytes a
/// block. A target that does not block-compress keeps RGBA8 or RGBA16F. `Data` and `Pixel`
/// images are never virtual and map to RGBA8 here.
pub fn vt_page_format(
    usage: TextureUsage,
    hdr: bool,
    bc6h_safe: bool,
    compression: Compression,
) -> VtPageFormat {
    let block = compression == Compression::Block;
    let etc2 = compression == Compression::Etc2;
    match (hdr, usage) {
        (true, _) if block && bc6h_safe => VtPageFormat::Bc6hUfloat,
        (true, _) if etc2 && bc6h_safe => VtPageFormat::Rgb9e5Ufloat,
        (true, _) => VtPageFormat::Rgba16Float,
        (false, TextureUsage::Color) if block => VtPageFormat::Bc7Srgb,
        (false, TextureUsage::Color) if etc2 => VtPageFormat::Etc2Rgba8Srgb,
        (false, TextureUsage::Color | TextureUsage::Pixel) => VtPageFormat::Rgba8Srgb,
        (false, TextureUsage::Linear) if block => VtPageFormat::Bc7Unorm,
        (false, TextureUsage::Linear) if etc2 => VtPageFormat::Etc2Rgba8Unorm,
        (false, TextureUsage::Normal) if block => VtPageFormat::Bc5Unorm,
        (false, TextureUsage::Normal) if etc2 => VtPageFormat::EacRg11Unorm,
        (false, _) => VtPageFormat::Rgba8Unorm,
    }
}

/// How the cook cuts virtual textures, from the renderer's settings: the page size must be the
/// runtime's, which refuses a texture cooked at another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VtCookSettings {
    /// `r.vt.page_size`: texels a page side before its border, a power of two from 64 to 256.
    pub page_texels: u32,
}

impl Default for VtCookSettings {
    fn default() -> Self {
        Self { page_texels: 128 }
    }
}

impl VtCookSettings {
    /// The project's saved values for the renderer, relative to the project.
    pub const CONFIG_PATH: &'static str = "config/renderer.ron";

    /// `r.vt.page_size` clamped and rounded down to a power of two, as the runtime reads it;
    /// unset keeps the default.
    pub fn from_values(values: &Values) -> Self {
        let mut out = Self::default();
        if let Some(v) = values
            .get("r.vt.page_size")
            .and_then(SettingValue::as_f64)
            .filter(|v| v.is_finite())
        {
            let v = v.clamp(64.0, 256.0) as u32;
            out.page_texels = 1 << (31 - v.leading_zeros());
        }
        out
    }

    /// The project's values; unset keys and a missing file keep the defaults.
    pub fn load(project_root: &Path) -> Result<Self, AssetError> {
        let path = project_root.join(Self::CONFIG_PATH);
        match std::fs::read_to_string(&path) {
            Ok(text) => Values::from_ron(&text)
                .map(|values| Self::from_values(&values))
                .map_err(|e| AssetError::Ron(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(AssetError::Ron(format!("{}: {e}", path.display()))),
        }
    }
}

/// What one virtual texture cook is asked for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VirtualRequest {
    pub usage: TextureUsage,
    pub compression: Compression,
    pub address: VtAddress,
    pub page_texels: u32,
    pub bc7_quality: Bc7Quality,
    /// `cook.vt_fallback_px`: the fallback texture's larger side at most.
    pub fallback_px: u32,
}

/// A virtual texture's cook: its `MVTX` pages and the small ordinary image that stands in for
/// it wherever virtual textures are not sampled.
pub(crate) struct VirtualCook {
    pub pages: Vec<u8>,
    pub fallback: TextureIr,
}

/// Cooks `texture` to `MVTX` pages on `jobs`, one job a page, and box-halves it to its
/// fallback image.
pub(crate) fn cook_virtual(
    texture: &TextureIr,
    request: &VirtualRequest,
    jobs: &JobSystem,
) -> Result<VirtualCook, AssetError> {
    texture.validate()?;
    if matches!(request.usage, TextureUsage::Data | TextureUsage::Pixel) {
        return Err(AssetError::Texture(format!(
            "{}: a {} image keeps its exact texels and cannot be virtual",
            texture.name,
            request.usage.as_str()
        )));
    }
    let refuse = |e: VtFormatError| AssetError::Texture(format!("{}: {e}", texture.name));
    let (w, h) = (texture.width, texture.height);
    match &texture.pixels {
        Pixels::Rgba8(rgba) => {
            let format = vt_page_format(request.usage, false, false, request.compression);
            let desc = VtCookDesc {
                page_texels: request.page_texels,
                format,
                address: request.address,
                bc7_quality: request.bc7_quality,
            };
            let pages = cook_virtual_texture(w, h, rgba, &desc, jobs).map_err(refuse)?;
            let srgb = request.usage.is_srgb();
            let mut level: Vec<[u8; 4]> = rgba.as_chunks::<4>().0.to_vec();
            let (fw, fh) = shrink(jobs, &mut level, w, h, request.fallback_px, &|t| {
                average(srgb, t)
            });
            Ok(VirtualCook {
                pages,
                fallback: TextureIr {
                    name: texture.name.clone(),
                    width: fw,
                    height: fh,
                    pixels: Pixels::Rgba8(level.concat()),
                    srgb: texture.srgb,
                },
            })
        }
        Pixels::RgbaF32(values) => {
            // BC6H holds no alpha and no negative value, and a normal map is never BC6H: the
            // texture cook's rule, so a virtual HDR texture and its fallback agree.
            let bc6h_safe = request.usage != TextureUsage::Normal
                && values
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| p[3] == 1.0 && p[..3].iter().all(|c| !c.is_finite() || *c >= 0.0));
            let format = vt_page_format(request.usage, true, bc6h_safe, request.compression);
            let desc = VtCookDesc {
                page_texels: request.page_texels,
                format,
                address: request.address,
                bc7_quality: request.bc7_quality,
            };
            let halves: Vec<u16> = values.iter().map(|v| f32_to_f16(*v)).collect();
            let pages = cook_virtual_texture_hdr(w, h, &halves, &desc, jobs).map_err(refuse)?;
            let mut level: Vec<[f32; 4]> = values.as_chunks::<4>().0.to_vec();
            let (fw, fh) = shrink(jobs, &mut level, w, h, request.fallback_px, &|t| {
                std::array::from_fn(|c| ((t[0][c] + t[1][c]) + (t[2][c] + t[3][c])) * 0.25)
            });
            Ok(VirtualCook {
                pages,
                fallback: TextureIr {
                    name: texture.name.clone(),
                    width: fw,
                    height: fh,
                    pixels: Pixels::RgbaF32(level.concat()),
                    srgb: false,
                },
            })
        }
    }
}

/// Box-halves `level` (`w` × `h`) until its larger side is at most `max`; its new size.
fn shrink<T: Copy + Send + Sync>(
    jobs: &JobSystem,
    level: &mut Vec<T>,
    mut w: u32,
    mut h: u32,
    max: u32,
    mean: &(impl Fn([T; 4]) -> T + Sync),
) -> (u32, u32) {
    while w.max(h) > max.max(1) {
        *level = half(jobs, level, w, h, mean);
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
    }
    (w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_srgb_table_round_trips_every_code() {
        for code in 0..=255u8 {
            assert_eq!(
                linear16_to_srgb(u32::from(SRGB_TO_LINEAR16[usize::from(code)])),
                code
            );
        }
        assert_eq!(linear16_to_srgb(65535), 255);
        assert_eq!(linear16_to_srgb(0), 0);
    }

    #[test]
    fn hdr_mips_average_halves() {
        let h = |v: f32| f32_to_f16(v);
        let t = [
            [h(1.0), h(0.0), h(-2.0), h(1.0)],
            [h(3.0), h(0.0), h(2.0), h(1.0)],
            [h(1000.0), h(0.5), h(0.0), h(1.0)],
            [h(0.0), h(0.5), h(0.0), h(1.0)],
        ];
        let m = average_hdr(t).map(f16_to_f32);
        assert_eq!(m, [251.0, 0.25, 0.0, 1.0]);
    }

    #[test]
    fn srgb_is_averaged_in_linear_light() {
        let black = [0u8, 0, 0, 0];
        let white = [255u8, 255, 255, 255];
        let mixed = average(true, [black, white, black, white]);
        // Half of full linear light is sRGB 188, not 128; alpha averages as it is.
        assert_eq!(mixed, [188, 188, 188, 128]);
        let plain = average(false, [black, white, black, white]);
        assert_eq!(plain, [128, 128, 128, 128]);
    }
}
