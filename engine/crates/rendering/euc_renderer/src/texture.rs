//! Cooked textures to the GPU (APIPE-01). [`upload_cooked_texture`] creates the RHI format that
//! matches the cook's (BC7, BC5, BC6H, RGBA16F or RGBA8) and copies every mip in as it is, so
//! loading does no format conversion. Only when the adapter has no BC support (`DeviceCaps::
//! texture_compression_bc`), or a block texture's size is not whole blocks, are the levels
//! decoded on the CPU instead: to RGBA8, or to RGBA16F for BC6H so HDR stays HDR.
//!
//! The `web-client-etc2` cook's formats (APIPE-50) upload as they are where the adapter has
//! `texture-compression-etc2` (ETC2 and EAC RG11; EAC RG11 is two-channel as BC5 is), and
//! RGB9E5 everywhere, since `rgb9e5ufloat` is core. Elsewhere the CPU path reads every format,
//! so a package cooked for another adapter still loads, more slowly and larger.
//!
//! BC5 holds a normal map's X and Y only: sampled as is, blue is 0 and the shader rebuilds Z
//! (`NormalMapUnpack { two_channel: true }`). The CPU fallback rebuilds Z itself, so
//! [`UploadedTexture::two_channel`] says which a material should expect.

use euc_asset_format::{CookedTexture, TextureFamily, TextureFormat};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureUsage};

use crate::RenderError;

/// A texture [`upload_cooked_texture`] made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadedTexture {
    pub texture: Texture,
    pub format: Format,
    /// True when the levels were decoded on the CPU: to RGBA8, or to RGBA16F for BC6H.
    pub cpu_decoded: bool,
    /// True for BC5 uploaded as is: red and green hold X and Y, and Z is rebuilt in the shader.
    pub two_channel: bool,
}

/// The RHI format a cooked format uploads as when the GPU takes it as it is. `None` is kept
/// for a format the RHI has no value for; every format has one today.
pub fn gpu_format(format: TextureFormat) -> Option<Format> {
    Some(match format {
        TextureFormat::Rgba8 => Format::Rgba8Unorm,
        TextureFormat::Rgba8Srgb => Format::Rgba8UnormSrgb,
        TextureFormat::Bc7 => Format::Bc7RgbaUnorm,
        TextureFormat::Bc7Srgb => Format::Bc7RgbaUnormSrgb,
        TextureFormat::Bc5 => Format::Bc5RgUnorm,
        TextureFormat::Rgba16F => Format::Rgba16Float,
        TextureFormat::Bc6h => Format::Bc6hRgbUfloat,
        TextureFormat::Etc2Rgb8 => Format::Etc2Rgb8Unorm,
        TextureFormat::Etc2Rgb8Srgb => Format::Etc2Rgb8UnormSrgb,
        TextureFormat::Etc2Rgba8 => Format::Etc2Rgba8Unorm,
        TextureFormat::Etc2Rgba8Srgb => Format::Etc2Rgba8UnormSrgb,
        TextureFormat::EacRg11 => Format::EacRg11Unorm,
        TextureFormat::Rgb9e5 => Format::Rgb9e5Ufloat,
    })
}

/// Creates a sampled texture with every mip of `cooked`. `usage` adds to `SAMPLED`.
pub fn upload_cooked_texture(
    device: &Device,
    label: &str,
    cooked: &CookedTexture,
    usage: TextureUsage,
) -> Result<UploadedTexture, RenderError> {
    let bad = |why: String| RenderError::BadTexture(format!("{label}: {why}"));
    if cooked.width == 0 || cooked.height == 0 || cooked.mips.is_empty() {
        return Err(bad("no texels".into()));
    }
    let mips = cooked.mips.len().min(usize::from(u16::MAX)) as u16;
    let whole_blocks = cooked.width.is_multiple_of(4) && cooked.height.is_multiple_of(4);
    // Each family is checked against its own caps flag (APIPE-50 C4).
    let supported = match cooked.format.family() {
        TextureFamily::Uncompressed => true,
        TextureFamily::Bc => device.caps().texture_compression_bc && whole_blocks,
        TextureFamily::Etc2 => device.caps().texture_compression_etc2 && whole_blocks,
    };
    let usage = usage | TextureUsage::SAMPLED;
    if let Some(format) = gpu_format(cooked.format).filter(|_| supported) {
        let desc =
            TextureDesc::d2(label, cooked.width, cooked.height, format, usage).with_mips(mips);
        let levels: Vec<&[u8]> = cooked.mips.iter().map(Vec::as_slice).collect();
        let texture = device.create_texture_with_levels(&desc, &levels)?;
        return Ok(UploadedTexture {
            texture,
            format,
            cpu_decoded: false,
            two_channel: matches!(cooked.format, TextureFormat::Bc5 | TextureFormat::EacRg11),
        });
    }
    let hdr = matches!(cooked.format, TextureFormat::Bc6h | TextureFormat::Rgb9e5);
    let format = if hdr {
        Format::Rgba16Float
    } else if cooked.format.is_srgb() {
        Format::Rgba8UnormSrgb
    } else {
        Format::Rgba8Unorm
    };
    let decoded = (0..cooked.mips.len())
        .map(|level| {
            if hdr {
                cooked.level_rgba16f(level)
            } else {
                cooked.level_rgba8(level)
            }
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| bad(e.to_string()))?;
    let levels: Vec<&[u8]> = decoded.iter().map(Vec::as_slice).collect();
    let desc = TextureDesc::d2(label, cooked.width, cooked.height, format, usage).with_mips(mips);
    let texture = device.create_texture_with_levels(&desc, &levels)?;
    Ok(UploadedTexture {
        texture,
        format,
        cpu_decoded: true,
        two_channel: false,
    })
}
