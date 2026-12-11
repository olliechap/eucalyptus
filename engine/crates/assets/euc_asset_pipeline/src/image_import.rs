//! JPEG and KTX2 import, and the image sniffing every texture path uses.
//!
//! JPEG decodes through the `image` crate's `jpeg` feature to sRGB RGBA8. KTX2 is read with the
//! `ktx2` crate: one 2D image (no array layers, cube faces or depth), no supercompression, in a
//! format the cooked texture has (`R8G8B8A8_UNORM`/`_SRGB`, `R16G16B16A16_SFLOAT`,
//! `BC5_UNORM_BLOCK`, `BC6H_UFLOAT_BLOCK`, `BC7_UNORM_BLOCK`/`_SRGB_BLOCK`). Its levels are kept as they are, so a
//! cook passes block-compressed levels through without encoding them again. Sizes are checked
//! against [`MAX_IMAGE_PIXELS`](crate::MAX_IMAGE_PIXELS) before any pixels are allocated.
//!
//! The JPEG and KTX2 decoders and the JPEG encoder need the `import` feature; without it they
//! return an error that names it, and so does every texture decode here that reaches them
//! (APIPE-37).

#[cfg(import)]
use std::io::Cursor;

use crate::content::texture_ir;
#[cfg(not(import))]
use crate::import_off;
use crate::ir::TextureIr;
#[cfg(import)]
use crate::raster::{check_size, MAX_IMAGE_PIXELS};
use crate::raster::{decode_exr, decode_png_texture, is_exr};
use crate::texture::{CookedTexture, TextureFormat};
use crate::AssetError;
#[cfg(import)]
use crate::TextureUsage;

const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
const JPEG_MAGIC: &[u8] = &[0xff, 0xd8, 0xff];
const KTX2_MAGIC: &[u8] = &[
    0xab, b'K', b'T', b'X', b' ', b'2', b'0', 0xbb, 0x0d, 0x0a, 0x1a, 0x0a,
];

/// The Vulkan formats a KTX2 file may hold, and the cooked format each becomes.
const KTX2_FORMATS: &[(u32, TextureFormat)] = &[
    (37, TextureFormat::Rgba8),
    (43, TextureFormat::Rgba8Srgb),
    (97, TextureFormat::Rgba16F),
    (143, TextureFormat::Bc6h),
    (141, TextureFormat::Bc5),
    (145, TextureFormat::Bc7),
    (146, TextureFormat::Bc7Srgb),
];

/// True when the bytes start with the JPEG start-of-image marker.
pub fn is_jpeg(bytes: &[u8]) -> bool {
    bytes.starts_with(JPEG_MAGIC)
}

/// True when the bytes start with the KTX2 identifier.
pub fn is_ktx2(bytes: &[u8]) -> bool {
    bytes.starts_with(KTX2_MAGIC)
}

/// The bytes a KTX2 file's levels hold, every mip, read from its level index without copying
/// them (APIPE-45): what decoding it holds besides the image it returns. 0 for any other image,
/// and for a KTX2 whose index does not read, whose decode then fails. Only the mesh importers
/// call it, so a build with `import` alone (`euc_renderer_vt`) leaves it out.
#[cfg(all(mesh, import))]
pub(crate) fn ktx2_level_bytes(bytes: &[u8]) -> u64 {
    if !is_ktx2(bytes) {
        return 0;
    }
    ktx2::Reader::new(bytes).map_or(0, |reader| {
        reader
            .levels()
            .map(|level| level.data.len() as u64)
            .fold(0, u64::saturating_add)
    })
}

/// Without the `import` feature no KTX2 decodes, so none holds anything. Only the mesh importers
/// call it, so a build without them (the 2D client on wasm32) leaves it out.
#[cfg(all(mesh, not(import)))]
pub(crate) fn ktx2_level_bytes(_bytes: &[u8]) -> u64 {
    0
}

/// Decodes any image the pipeline reads (PNG, JPEG, EXR or KTX2), told apart by its first bytes.
/// A KTX2 gives its top level.
pub fn decode_texture(bytes: &[u8]) -> Result<TextureIr, AssetError> {
    if is_exr(bytes) {
        decode_exr(bytes)
    } else if is_jpeg(bytes) {
        decode_jpeg_texture(bytes)
    } else if is_ktx2(bytes) {
        texture_ir(&decode_ktx2(bytes)?)
    } else if bytes.starts_with(PNG_MAGIC) {
        decode_png_texture(bytes)
    } else {
        Err(AssetError::Texture(
            "not a PNG, JPEG, EXR or KTX2 image".into(),
        ))
    }
}

/// Decodes a data image ([`TextureUsage::Data`]): an 8-bit PNG as
/// RGBA8 with every texel as authored, `srgb` false. Palette and 8-bit grey PNGs expand exactly.
/// HDR (EXR), JPEG, KTX2, 16-bit PNG and grey PNGs below 8 bits are refused: a data image is
/// 8-bit and lossless.
pub fn decode_data_texture(bytes: &[u8]) -> Result<TextureIr, AssetError> {
    let refuse = |what: &str| {
        Err(AssetError::Texture(format!(
            "a data image must be an 8-bit PNG, not {what}"
        )))
    };
    if is_exr(bytes) {
        return refuse("an HDR (EXR) image");
    }
    if is_jpeg(bytes) {
        return refuse("a JPEG (lossy)");
    }
    if is_ktx2(bytes) {
        return refuse("a KTX2");
    }
    if !bytes.starts_with(PNG_MAGIC) {
        return refuse("an unknown format");
    }
    match png_header(bytes) {
        Some((depth, _)) if depth > 8 => return refuse("a 16-bit PNG"),
        // Grey below 8 bits is scaled to 0-255 by the decoder, not copied as authored.
        Some((depth, PNG_GREY)) if depth < 8 => return refuse("a grey PNG below 8 bits"),
        _ => {}
    }
    let mut texture = decode_png_texture(bytes)?;
    texture.srgb = false;
    Ok(texture)
}

/// Decodes a pixel image ([`TextureUsage::Pixel`]) as a colour image is decoded, refusing what
/// cannot keep exact sRGB texels: HDR (EXR) and KTX2, whose levels are already made.
pub fn decode_pixel_texture(bytes: &[u8]) -> Result<TextureIr, AssetError> {
    let refuse = |what: &str| {
        Err(AssetError::Texture(format!(
            "a pixel image must be an 8-bit image, not {what}"
        )))
    };
    if is_exr(bytes) {
        return refuse("an HDR (EXR) image");
    }
    if is_ktx2(bytes) {
        return refuse("a KTX2");
    }
    let mut texture = decode_texture(bytes)?;
    texture.srgb = true;
    Ok(texture)
}

/// PNG colour type 0: greyscale.
const PNG_GREY: u8 = 0;

/// The bit depth and colour type in a PNG's IHDR, which is always the first chunk.
fn png_header(bytes: &[u8]) -> Option<(u8, u8)> {
    (bytes.get(12..16)? == b"IHDR").then_some((*bytes.get(24)?, *bytes.get(25)?))
}

/// Decodes a JPEG. Needs the `import` feature.
#[cfg(not(import))]
pub fn decode_jpeg_texture(_bytes: &[u8]) -> Result<TextureIr, AssetError> {
    Err(import_off("jpeg"))
}

/// Encodes a JPEG. Needs the `import` feature.
#[cfg(not(import))]
pub fn encode_jpeg(
    _width: u32,
    _height: u32,
    _rgba: &[u8],
    _quality: u8,
) -> Result<Vec<u8>, AssetError> {
    Err(import_off("jpeg"))
}

/// Reads a KTX2 file. Needs the `import` feature.
#[cfg(not(import))]
pub fn decode_ktx2(_bytes: &[u8]) -> Result<CookedTexture, AssetError> {
    Err(import_off("ktx2"))
}

/// Decodes a JPEG to sRGB RGBA8.
#[cfg(import)]
pub fn decode_jpeg_texture(bytes: &[u8]) -> Result<TextureIr, AssetError> {
    let fail = |e: image::ImageError| AssetError::Texture(format!("jpeg: {e}"));
    let (width, height) =
        image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Jpeg)
            .into_dimensions()
            .map_err(fail)?;
    check_size(u64::from(width), u64::from(height))?;
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_IMAGE_PIXELS * 4 + (64 << 20));
    reader.limits(limits);
    let rgba = reader.decode().map_err(fail)?.to_rgba8();
    Ok(TextureIr {
        name: String::new(),
        width,
        height,
        pixels: crate::ir::Pixels::Rgba8(rgba.into_raw()),
        srgb: true,
    })
}

/// Encodes RGBA8 pixels as a JPEG (alpha dropped), for tests and tools.
#[cfg(import)]
pub fn encode_jpeg(
    width: u32,
    height: u32,
    rgba: &[u8],
    quality: u8,
) -> Result<Vec<u8>, AssetError> {
    if rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return Err(AssetError::Texture(
            "jpeg: pixel count does not match the size".into(),
        ));
    }
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100))
        .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|e| AssetError::Texture(format!("jpeg: {e}")))?;
    Ok(out)
}

/// Reads a KTX2 file's levels as a cooked texture, unnamed and with colour usage for an sRGB
/// format, linear otherwise.
#[cfg(import)]
pub fn decode_ktx2(bytes: &[u8]) -> Result<CookedTexture, AssetError> {
    let fail = |m: String| AssetError::Texture(format!("ktx2: {m}"));
    let reader = ktx2::Reader::new(bytes).map_err(|e| fail(format!("{e:?}")))?;
    let header = reader.header();
    if header.supercompression_scheme.is_some() {
        return Err(fail("supercompressed files are not supported".into()));
    }
    if header.pixel_depth > 1 || header.layer_count > 1 || header.face_count != 1 {
        return Err(fail(
            "only one 2D image is supported (no depth, array layers or cube faces)".into(),
        ));
    }
    let raw = header.format.map(|f| f.value()).unwrap_or(0);
    let format = KTX2_FORMATS
        .iter()
        .find(|(vk, _)| *vk == raw)
        .map(|(_, format)| *format)
        .ok_or_else(|| {
            fail(format!(
                "format {raw} is not supported (RGBA8, RGBA16F, BC5, BC6H, BC7 are)"
            ))
        })?;
    let (width, height) = (header.pixel_width, header.pixel_height.max(1));
    check_size(u64::from(width), u64::from(height))?;
    let levels = header.level_count.max(1) as usize;
    if levels > 32 || (width.max(height) >> (levels - 1)) == 0 {
        return Err(fail(format!("{levels} levels for {width}x{height}")));
    }
    let mut out = CookedTexture {
        name: String::new(),
        format,
        usage: if matches!(format, TextureFormat::Rgba8Srgb | TextureFormat::Bc7Srgb) {
            TextureUsage::Color
        } else {
            TextureUsage::Linear
        },
        width,
        height,
        mips: Vec::with_capacity(levels),
    };
    for (level, data) in reader.levels().enumerate() {
        let (w, h) = out.level_size(level);
        let expected = format.level_bytes(w, h);
        if Some(data.data.len()) != expected {
            return Err(fail(format!(
                "level {level} has {} bytes, not {}",
                data.data.len(),
                expected.map_or_else(
                    || "a size that fits in memory".to_string(),
                    |n| n.to_string()
                )
            )));
        }
        out.mips.push(data.data.to_vec());
    }
    Ok(out)
}

/// Writes a cooked texture's levels as a KTX2 file, for tests and tools. Normal-map BC5 is
/// written as plain BC5.
pub fn encode_ktx2(texture: &CookedTexture) -> Result<Vec<u8>, AssetError> {
    let vk = KTX2_FORMATS
        .iter()
        .find(|(_, format)| *format == texture.format)
        .map(|(vk, _)| *vk)
        .ok_or_else(|| AssetError::Texture("ktx2: no Vulkan format".into()))?;
    let levels = texture.mips.len();
    let index_end = 80 + 24 * levels;
    // The smallest data format descriptor: just its total size, so readers see no blocks.
    let dfd_offset = index_end;
    let dfd_length = 4usize;
    let mut data_offset = (dfd_offset + dfd_length).next_multiple_of(16);
    let mut out = Vec::new();
    out.extend_from_slice(KTX2_MAGIC);
    let type_size = if texture.format == TextureFormat::Rgba16F {
        2
    } else {
        1
    };
    for word in [
        vk,
        type_size,
        texture.width,
        texture.height,
        0,
        0,
        1,
        levels as u32,
        0,
        dfd_offset as u32,
        dfd_length as u32,
        (dfd_offset + dfd_length) as u32,
        0,
    ] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    for mip in &texture.mips {
        for value in [data_offset as u64, mip.len() as u64, mip.len() as u64] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        data_offset = (data_offset + mip.len()).next_multiple_of(16);
    }
    out.extend_from_slice(&(dfd_length as u32).to_le_bytes());
    for mip in &texture.mips {
        out.resize(out.len().next_multiple_of(16), 0);
        out.extend_from_slice(mip);
    }
    // Readers want a byte past the last section.
    out.push(0);
    Ok(out)
}
