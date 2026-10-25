//! Cooked textures to the GPU (APIPE-01). [`upload_cooked_texture`] creates the RHI format that
//! matches the cook's (BC7, BC5, BC6H, RGBA16F or RGBA8) and copies every mip in as it is, so
//! loading does no format conversion. Only when the adapter has no BC support (`DeviceCaps::
//! texture_compression_bc`), or a block texture's size is not whole blocks, are the levels
//! decoded on the CPU instead: to RGBA8, or to RGBA16F for BC6H so HDR stays HDR.
//!
//! BC5 holds a normal map's X and Y only: sampled as is, blue is 0 and the shader rebuilds Z
//! (`NormalMapUnpack { two_channel: true }`). The CPU fallback rebuilds Z itself, so
//! [`UploadedTexture::two_channel`] says which a material should expect.

use euc_asset_pipeline::{CookedTexture, TextureFormat};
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

/// The RHI format a cooked format uploads as when the GPU takes it as it is.
pub fn gpu_format(format: TextureFormat) -> Format {
    match format {
        TextureFormat::Rgba8 => Format::Rgba8Unorm,
        TextureFormat::Rgba8Srgb => Format::Rgba8UnormSrgb,
        TextureFormat::Bc7 => Format::Bc7RgbaUnorm,
        TextureFormat::Bc7Srgb => Format::Bc7RgbaUnormSrgb,
        TextureFormat::Bc5 => Format::Bc5RgUnorm,
        TextureFormat::Rgba16F => Format::Rgba16Float,
        TextureFormat::Bc6h => Format::Bc6hRgbUfloat,
    }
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
    let as_is = !cooked.format.is_block() || (device.caps().texture_compression_bc && whole_blocks);
    let usage = usage | TextureUsage::SAMPLED;
    if as_is {
        let format = gpu_format(cooked.format);
        let desc =
            TextureDesc::d2(label, cooked.width, cooked.height, format, usage).with_mips(mips);
        let levels: Vec<&[u8]> = cooked.mips.iter().map(Vec::as_slice).collect();
        let texture = device.create_texture_with_levels(&desc, &levels)?;
        return Ok(UploadedTexture {
            texture,
            format,
            cpu_decoded: false,
            two_channel: cooked.format == TextureFormat::Bc5,
        });
    }
    let format = match cooked.format {
        TextureFormat::Bc7Srgb => Format::Rgba8UnormSrgb,
        TextureFormat::Bc6h => Format::Rgba16Float,
        _ => Format::Rgba8Unorm,
    };
    let decoded = (0..cooked.mips.len())
        .map(|level| match cooked.format {
            TextureFormat::Bc6h => cooked.level_rgba16f(level),
            _ => cooked.level_rgba8(level),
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
