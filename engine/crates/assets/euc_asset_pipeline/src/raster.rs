//! PNG and EXR decoding into [`TextureIr`], with size limits checked before pixels are
//! allocated. The decoders and the EXR encoder need the `import` feature; without it they
//! return an error that names it (APIPE-37).

#[cfg(import)]
use std::io::Cursor;

#[cfg(not(import))]
use crate::import_off;
#[cfg(import)]
use crate::ir::Pixels;
use crate::ir::TextureIr;
use crate::AssetError;

/// The largest image the importers accept, in pixels (16384 x 16384): the largest cooked
/// texture `CookedTexture::decode` reads back (APIPE-31).
pub const MAX_IMAGE_PIXELS: u64 = euc_asset_format::MAX_TEXTURE_PIXELS;

/// True when the bytes start with the OpenEXR magic number.
pub fn is_exr(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x76, 0x2f, 0x31, 0x01])
}

/// Decodes a PNG to 8-bit RGBA. Colour PNGs are sRGB. Needs the `import` feature.
#[cfg(not(import))]
pub fn decode_png_texture(_bytes: &[u8]) -> Result<TextureIr, AssetError> {
    Err(import_off("png"))
}

/// Decodes an EXR. Needs the `import` feature.
#[cfg(not(import))]
pub fn decode_exr(_bytes: &[u8]) -> Result<TextureIr, AssetError> {
    Err(import_off("exr"))
}

/// Writes an EXR. Needs the `import` feature.
#[cfg(not(import))]
pub fn encode_exr(
    _width: u32,
    _height: u32,
    _rgba: &[f32],
    _half: bool,
) -> Result<Vec<u8>, AssetError> {
    Err(import_off("exr"))
}

/// Decodes a PNG to 8-bit RGBA. Colour PNGs are sRGB.
#[cfg(import)]
pub fn decode_png_texture(bytes: &[u8]) -> Result<TextureIr, AssetError> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_IMAGE_PIXELS * 4 + (64 << 20));
    reader.limits(limits);
    let (width, height) =
        image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png)
            .into_dimensions()
            .map_err(|e| AssetError::Png(e.to_string()))?;
    check_size(width as u64, height as u64)?;
    let rgba = reader
        .decode()
        .map_err(|e| AssetError::Png(e.to_string()))?
        .to_rgba8();
    Ok(TextureIr {
        name: String::new(),
        width,
        height,
        pixels: Pixels::Rgba8(rgba.into_raw()),
        srgb: true,
    })
}

/// The most an EXR's pixel data can be compressed: deflate tops out near 1032:1, and PIZ's run
/// codes stay under this.
#[cfg(import)]
const EXR_MAX_RATIO: u64 = 4096;

#[cfg(import)]
pub(crate) fn check_size(width: u64, height: u64) -> Result<(), AssetError> {
    if width == 0 || height == 0 || width.saturating_mul(height) > MAX_IMAGE_PIXELS {
        return Err(AssetError::Texture(format!(
            "{width}x{height} is empty or larger than {MAX_IMAGE_PIXELS} pixels"
        )));
    }
    Ok(())
}

/// Decodes the first RGBA layer of an EXR (half or float, scanline or tiled) at full
/// resolution, as linear float RGBA. A missing alpha channel reads as 1.
#[cfg(import)]
pub fn decode_exr(bytes: &[u8]) -> Result<TextureIr, AssetError> {
    use exr::prelude::*;
    let fail = |e: exr::error::Error| AssetError::Exr(e.to_string());
    let meta = exr::meta::MetaData::read_from_buffered(Cursor::new(bytes), false).map_err(fail)?;
    let header = meta
        .headers
        .first()
        .ok_or_else(|| AssetError::Exr("no layers".into()))?;
    if meta.headers.iter().any(|h| h.deep) {
        return Err(AssetError::Exr("deep data is not supported".into()));
    }
    check_size(header.layer_size.0 as u64, header.layer_size.1 as u64)?;
    for h in meta.headers.iter() {
        check_size(h.layer_size.0 as u64, h.layer_size.1 as u64)?;
    }
    // The decoder sizes its buffers from the header, so a header claiming more pixels than the
    // file could hold is refused before anything is allocated. No EXR compression packs one
    // half-float channel tighter than this.
    let pixels = header.layer_size.0 as u64 * header.layer_size.1 as u64;
    if pixels.saturating_mul(2) > (bytes.len() as u64).saturating_mul(EXR_MAX_RATIO) {
        return Err(AssetError::Exr(format!(
            "{}x{} pixels do not fit in {} bytes",
            header.layer_size.0,
            header.layer_size.1,
            bytes.len()
        )));
    }
    let image = read()
        .no_deep_data()
        .largest_resolution_level()
        .rgba_channels(
            |size, _| (size.0, vec![0.0f32; size.0 * size.1 * 4]),
            |(width, pixels): &mut (usize, Vec<f32>), pos, (r, g, b, a): (f32, f32, f32, f32)| {
                let at = (pos.1 * *width + pos.0) * 4;
                pixels[at..at + 4].copy_from_slice(&[r, g, b, a]);
            },
        )
        .first_valid_layer()
        .all_attributes()
        .from_buffered(Cursor::new(bytes))
        .map_err(fail)?;
    let size = image.layer_data.size;
    let (_, pixels) = image.layer_data.channel_data.pixels;
    let pixels = pixels
        .into_iter()
        .map(|v| if v.is_finite() { v } else { 0.0 })
        .collect();
    Ok(TextureIr {
        name: String::new(),
        width: size.0 as u32,
        height: size.1 as u32,
        pixels: Pixels::RgbaF32(pixels),
        srgb: false,
    })
}

/// Writes linear float RGBA as an EXR (half or full float), for tests and tools.
#[cfg(import)]
pub fn encode_exr(
    width: u32,
    height: u32,
    rgba: &[f32],
    half: bool,
) -> Result<Vec<u8>, AssetError> {
    use exr::prelude::*;
    let (w, h) = (width as usize, height as usize);
    if rgba.len() != w * h * 4 || w == 0 || h == 0 {
        return Err(AssetError::Exr(
            "pixel count does not match the size".into(),
        ));
    }
    let mut out = Cursor::new(Vec::new());
    let at = |x: usize, y: usize, c: usize| rgba[(y * w + x) * 4 + c];
    let result = if half {
        Image::from_channels(
            (w, h),
            SpecificChannels::rgba(|p: Vec2<usize>| {
                (
                    f16::from_f32(at(p.0, p.1, 0)),
                    f16::from_f32(at(p.0, p.1, 1)),
                    f16::from_f32(at(p.0, p.1, 2)),
                    f16::from_f32(at(p.0, p.1, 3)),
                )
            }),
        )
        .write()
        .to_buffered(&mut out)
    } else {
        Image::from_channels(
            (w, h),
            SpecificChannels::rgba(|p: Vec2<usize>| {
                (
                    at(p.0, p.1, 0),
                    at(p.0, p.1, 1),
                    at(p.0, p.1, 2),
                    at(p.0, p.1, 3),
                )
            }),
        )
        .write()
        .to_buffered(&mut out)
    };
    result.map_err(|e| AssetError::Exr(e.to_string()))?;
    Ok(out.into_inner())
}

/// sRGB-encoded 8-bit preview of linear float pixels (clamped, no tone curve).
pub fn linear_to_srgb8(rgba: &[f32]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            [
                srgb_encode(p[0]),
                srgb_encode(p[1]),
                srgb_encode(p[2]),
                (p[3].clamp(0.0, 1.0) * 255.0).round() as u8,
            ]
        })
        .collect()
}

/// Linear 0..1 to an sRGB byte: the code whose interval holds `v`, found among
/// [`SRGB_ENCODE_THRESHOLD_BITS`], so it is the same on every host (APIPE-51; it was the
/// platform's `powf`). A value at a threshold takes the code above, as rounding half away from
/// zero did; below 0 (and NaN) is 0 and above 1 is 255.
pub fn srgb_encode(v: f32) -> u8 {
    SRGB_ENCODE_THRESHOLD_BITS.partition_point(|&t| f32::from_bits(t) <= v) as u8
}

/// An sRGB byte to linear 0..1, from [`SRGB_DECODE_BITS`] (APIPE-51).
pub fn srgb_decode(v: u8) -> f32 {
    f32::from_bits(SRGB_DECODE_BITS[usize::from(v)])
}

// The sRGB transfer function's values from a 60-digit decimal evaluation (`s / 12.92` at or
// below 0.04045, else `((s + 0.055) / 1.055)^2.4`), checked in so the cook calls no libm
// transcendental (APIPE-51, PIPE-D3): a decode value correctly rounded to f32, a threshold the
// least f32 at or above its boundary. `srgb_tables_hold` checks each against an f64 evaluation
// and pins their hash.

/// The linear value of each sRGB code `k`, at `s = k / 255`.
pub const SRGB_DECODE_BITS: [u32; 256] = [
    0x00000000, 0x399f22b4, 0x3a1f22b4, 0x3a6eb40e, 0x3a9f22b4, 0x3ac6eb61, 0x3aeeb40e, 0x3b0b3e5d,
    0x3b1f22b4, 0x3b33070a, 0x3b46eb61, 0x3b5b518e, 0x3b70f18f, 0x3b83e1c6, 0x3b8fe616, 0x3b9c87fd,
    0x3ba9c9b6, 0x3bb7ad6f, 0x3bc6354a, 0x3bd56360, 0x3be539c1, 0x3bf5ba71, 0x3c0373b6, 0x3c0c6153,
    0x3c15a705, 0x3c1f45be, 0x3c293e6b, 0x3c3391f7, 0x3c3e4149, 0x3c494d44, 0x3c54b6c9, 0x3c607eb4,
    0x3c6ca5df, 0x3c792d22, 0x3c830aa9, 0x3c89af9f, 0x3c9085dc, 0x3c978dc6, 0x3c9ec7c2, 0x3ca63433,
    0x3cadd37d, 0x3cb5a602, 0x3cbdac21, 0x3cc5e63a, 0x3cce54ac, 0x3cd6f7d5, 0x3cdfd010, 0x3ce8ddba,
    0x3cf2212d, 0x3cfb9ac3, 0x3d02a56a, 0x3d0798dd, 0x3d0ca7e6, 0x3d11d2af, 0x3d171964, 0x3d1c7c30,
    0x3d21fb3c, 0x3d2796b2, 0x3d2d4ebb, 0x3d332381, 0x3d39152b, 0x3d3f23e4, 0x3d454fd2, 0x3d4b991d,
    0x3d51ffec, 0x3d588468, 0x3d5f26b6, 0x3d65e6fd, 0x3d6cc563, 0x3d73c20e, 0x3d7add24, 0x3d810b65,
    0x3d84b793, 0x3d88732e, 0x3d8c3e48, 0x3d9018f4, 0x3d940344, 0x3d97fd49, 0x3d9c0715, 0x3da020ba,
    0x3da44a4a, 0x3da883d6, 0x3daccd6f, 0x3db12727, 0x3db5910f, 0x3dba0b38, 0x3dbe95b3, 0x3dc33090,
    0x3dc7dbe0, 0x3dcc97b4, 0x3dd1641d, 0x3dd6412b, 0x3ddb2eee, 0x3de02d76, 0x3de53cd4, 0x3dea5d18,
    0x3def8e51, 0x3df4d090, 0x3dfa23e5, 0x3dff885e, 0x3e027f06, 0x3e05427f, 0x3e080ea2, 0x3e0ae377,
    0x3e0dc104, 0x3e10a753, 0x3e13966a, 0x3e168e51, 0x3e198f0f, 0x3e1c98ac, 0x3e1fab30, 0x3e22c6a1,
    0x3e25eb07, 0x3e29186a, 0x3e2c4ed0, 0x3e2f8e42, 0x3e32d6c5, 0x3e362862, 0x3e39831f, 0x3e3ce703,
    0x3e405417, 0x3e43ca60, 0x3e4749e6, 0x3e4ad2af, 0x3e4e64c3, 0x3e520029, 0x3e55a4e7, 0x3e595305,
    0x3e5d0a89, 0x3e60cb7a, 0x3e6495df, 0x3e6869be, 0x3e6c471f, 0x3e702e07, 0x3e741e7e, 0x3e78188b,
    0x3e7c1c33, 0x3e8014bf, 0x3e822039, 0x3e84308b, 0x3e8645b8, 0x3e885fc3, 0x3e8a7eb0, 0x3e8ca281,
    0x3e8ecb3b, 0x3e90f8df, 0x3e932b72, 0x3e9562f6, 0x3e979f6f, 0x3e99e0e0, 0x3e9c274c, 0x3e9e72b6,
    0x3ea0c321, 0x3ea31890, 0x3ea57307, 0x3ea7d288, 0x3eaa3716, 0x3eaca0b6, 0x3eaf0f68, 0x3eb18332,
    0x3eb3fc15, 0x3eb67a14, 0x3eb8fd34, 0x3ebb8576, 0x3ebe12de, 0x3ec0a56e, 0x3ec33d2a, 0x3ec5da14,
    0x3ec87c30, 0x3ecb2380, 0x3ecdd008, 0x3ed081ca, 0x3ed338c9, 0x3ed5f508, 0x3ed8b68a, 0x3edb7d52,
    0x3ede4963, 0x3ee11abf, 0x3ee3f169, 0x3ee6cd65, 0x3ee9aeb5, 0x3eec955b, 0x3eef815c, 0x3ef272b8,
    0x3ef56974, 0x3ef86593, 0x3efb6716, 0x3efe6e00, 0x3f00bd2b, 0x3f02460c, 0x3f03d1a5, 0x3f055ff7,
    0x3f06f104, 0x3f0884cd, 0x3f0a1b54, 0x3f0bb499, 0x3f0d509f, 0x3f0eef65, 0x3f1090ef, 0x3f12353d,
    0x3f13dc50, 0x3f15862a, 0x3f1732cc, 0x3f18e237, 0x3f1a946e, 0x3f1c4970, 0x3f1e0140, 0x3f1fbbde,
    0x3f21794d, 0x3f23398c, 0x3f24fc9f, 0x3f26c285, 0x3f288b41, 0x3f2a56d2, 0x3f2c253c, 0x3f2df67f,
    0x3f2fca9c, 0x3f31a194, 0x3f337b6a, 0x3f35581d, 0x3f3737b0, 0x3f391a24, 0x3f3aff7a, 0x3f3ce7b2,
    0x3f3ed2cf, 0x3f40c0d2, 0x3f42b1bc, 0x3f44a58e, 0x3f469c49, 0x3f4895ef, 0x3f4a9280, 0x3f4c91ff,
    0x3f4e946c, 0x3f5099c9, 0x3f52a216, 0x3f54ad56, 0x3f56bb88, 0x3f58ccaf, 0x3f5ae0cc, 0x3f5cf7df,
    0x3f5f11ea, 0x3f612eef, 0x3f634eee, 0x3f6571e9, 0x3f6797e0, 0x3f69c0d5, 0x3f6becca, 0x3f6e1bbf,
    0x3f704db5, 0x3f7282ae, 0x3f74baab, 0x3f76f5ae, 0x3f7933b6, 0x3f7b74c6, 0x3f7db8de, 0x3f800000,
];

/// The least f32 at or above the linear value at each boundary between codes `k` and `k + 1`,
/// at `s = (k + 0.5) / 255`: an f32 at or past it takes code `k + 1`, as the exact boundary says.
pub const SRGB_ENCODE_THRESHOLD_BITS: [u32; 255] = [
    0x391f22b4, 0x39eeb40e, 0x3a46eb61, 0x3a8b3e5e, 0x3ab3070b, 0x3adacfb8, 0x3b014c33, 0x3b153089,
    0x3b2914df, 0x3b3cf936, 0x3b50f2d1, 0x3b65fb9b, 0x3b7c3403, 0x3b89d060, 0x3b962333, 0x3ba314bd,
    0x3bb0a731, 0x3bbedcb7, 0x3bcdb76d, 0x3bdd3967, 0x3bed64af, 0x3bfe3b46, 0x3c07df91, 0x3c10f91b,
    0x3c1a6b32, 0x3c2436c8, 0x3c2e5cc7, 0x3c38de1a, 0x3c43bba4, 0x3c4ef648, 0x3c5a8ee4, 0x3c668654,
    0x3c72dd71, 0x3c7f950f, 0x3c865702, 0x3c8d148f, 0x3c940396, 0x3c9b247c, 0x3ca277a6, 0x3ca9fd78,
    0x3cb1b653, 0x3cb9a298, 0x3cc1c2a9, 0x3cca16e3, 0x3cd29fa4, 0x3cdb5d4b, 0x3ce45032, 0x3ced78b5,
    0x3cf6d72e, 0x3d0035fc, 0x3d051bb4, 0x3d0a1cec, 0x3d0f39d0, 0x3d14728a, 0x3d19c745, 0x3d1f382c,
    0x3d24c567, 0x3d2a6f22, 0x3d303584, 0x3d3618b7, 0x3d3c18e4, 0x3d423632, 0x3d4870ca, 0x3d4ec8d2,
    0x3d553e73, 0x3d5bd1d3, 0x3d628318, 0x3d69526a, 0x3d703fee, 0x3d774bca, 0x3d7e7624, 0x3d82df90,
    0x3d869372, 0x3d8a56cb, 0x3d8e29ab, 0x3d920c27, 0x3d95fe4f, 0x3d9a0035, 0x3d9e11ec, 0x3da23384,
    0x3da66510, 0x3daaa6a0, 0x3daef847, 0x3db35a15, 0x3db7cc1b, 0x3dbc4e6b, 0x3dc0e114, 0x3dc58429,
    0x3dca37b9, 0x3dcefbd6, 0x3dd3d08f, 0x3dd8b5f5, 0x3dddac19, 0x3de2b30a, 0x3de7cad9, 0x3decf395,
    0x3df22d50, 0x3df77817, 0x3dfcd3fc, 0x3e012087, 0x3e03dfae, 0x3e06a77b, 0x3e0977f6, 0x3e0c5126,
    0x3e0f3314, 0x3e121dc5, 0x3e151143, 0x3e180d95, 0x3e1b12c2, 0x3e1e20d1, 0x3e2137cb, 0x3e2457b6,
    0x3e278099, 0x3e2ab27d, 0x3e2ded68, 0x3e313161, 0x3e347e70, 0x3e37d49c, 0x3e3b33ec, 0x3e3e9c67,
    0x3e420e15, 0x3e4588fb, 0x3e490d22, 0x3e4c9a90, 0x3e50314c, 0x3e53d15d, 0x3e577aca, 0x3e5b2d9a,
    0x3e5ee9d4, 0x3e62af7e, 0x3e667e9f, 0x3e6a573e, 0x3e6e3962, 0x3e722511, 0x3e761a52, 0x3e7a192c,
    0x3e7e21a5, 0x3e8119e2, 0x3e8327c7, 0x3e853a86, 0x3e875222, 0x3e896e9d, 0x3e8b8ffc, 0x3e8db641,
    0x3e8fe170, 0x3e92118b, 0x3e944696, 0x3e968095, 0x3e98bf89, 0x3e9b0377, 0x3e9d4c62, 0x3e9f9a4c,
    0x3ea1ed38, 0x3ea4452b, 0x3ea6a226, 0x3ea9042e, 0x3eab6b44, 0x3eadd76d, 0x3eb048aa, 0x3eb2bf00,
    0x3eb53a71, 0x3eb7bb00, 0x3eba40b1, 0x3ebccb85, 0x3ebf5b81, 0x3ec1f0a7, 0x3ec48af9, 0x3ec72a7c,
    0x3ec9cf32, 0x3ecc791e, 0x3ecf2842, 0x3ed1dca2, 0x3ed49641, 0x3ed75521, 0x3eda1946, 0x3edce2b2,
    0x3edfb168, 0x3ee2856a, 0x3ee55ebd, 0x3ee83d63, 0x3eeb215d, 0x3eee0ab1, 0x3ef0f95f, 0x3ef3ed6b,
    0x3ef6e6d8, 0x3ef9e5a8, 0x3efce9de, 0x3efff37e, 0x3f018145, 0x3f030b82, 0x3f049877, 0x3f062827,
    0x3f07ba92, 0x3f094fb9, 0x3f0ae79f, 0x3f0c8244, 0x3f0e1faa, 0x3f0fbfd2, 0x3f1162be, 0x3f13086e,
    0x3f14b0e4, 0x3f165c22, 0x3f180a29, 0x3f19bafa, 0x3f1b6e96, 0x3f1d24ff, 0x3f1ede36, 0x3f209a3c,
    0x3f225913, 0x3f241abc, 0x3f25df38, 0x3f27a689, 0x3f2970af, 0x3f2b3dad, 0x3f2d0d83, 0x3f2ee032,
    0x3f30b5bd, 0x3f328e24, 0x3f346968, 0x3f36478b, 0x3f38288f, 0x3f3a0c73, 0x3f3bf33a, 0x3f3ddce5,
    0x3f3fc975, 0x3f41b8eb, 0x3f43ab48, 0x3f45a08f, 0x3f4798bf, 0x3f4993db, 0x3f4b91e3, 0x3f4d92d8,
    0x3f4f96bd, 0x3f519d92, 0x3f53a758, 0x3f55b411, 0x3f57c3be, 0x3f59d65f, 0x3f5bebf7, 0x3f5e0486,
    0x3f60200e, 0x3f623e90, 0x3f64600c, 0x3f668485, 0x3f68abfb, 0x3f6ad670, 0x3f6d03e5, 0x3f6f345a,
    0x3f7167d2, 0x3f739e4d, 0x3f75d7cc, 0x3f781451, 0x3f7a53dd, 0x3f7c9671, 0x3f7edc0e,
];

/// The most decoded bytes all the images embedded in one scene may add up to (APIPE-24): 2 GiB,
/// so 32 embedded 4K textures at 8-bit RGBA fit, or 8 at float RGBA (16 bytes a pixel). A glTF
/// or FBX scene over it is refused, so a small file embedding many highly compressible large
/// images cannot exhaust memory. The import holds at most this plus the one image that crosses
/// it, which [`MAX_IMAGE_PIXELS`] bounds (1 GiB at 8-bit RGBA, 4 GiB at float RGBA).
///
/// A constant, not a setting (`docs/game-engine/settings.md`, "What stays a constant"): it
/// bounds untrusted input beside [`MAX_IMAGE_PIXELS`], and a project setting that raised it
/// would only weaken that bound. Pinned by `importers::the_scene_limits_are_pinned`.
pub const MAX_SCENE_IMAGE_BYTES: u64 = 2 << 30;

/// The bytes a decoded image holds: 4 a pixel at 8-bit RGBA, 16 at float RGBA.
#[cfg(mesh)]
pub(crate) fn decoded_bytes(texture: &crate::ir::TextureIr) -> u64 {
    match &texture.pixels {
        crate::ir::Pixels::Rgba8(p) => p.len() as u64,
        crate::ir::Pixels::RgbaF32(p) => p.len() as u64 * 4,
    }
}

/// What a scene's embedded images have decoded so far, in bytes, against
/// [`MAX_SCENE_IMAGE_BYTES`]. Once over, nothing more is decoded, so a scene holds at most the
/// budget plus one image; the importer then refuses the scene with [`ImageBudget::check`]. Only
/// the scene importers (`mesh`) use it.
#[cfg(mesh)]
pub(crate) struct ImageBudget {
    limit: u64,
    used: u64,
    over: bool,
}

#[cfg(mesh)]
impl Default for ImageBudget {
    fn default() -> Self {
        Self::new(MAX_SCENE_IMAGE_BYTES)
    }
}

#[cfg(mesh)]
impl ImageBudget {
    pub(crate) fn new(limit: u64) -> Self {
        Self {
            limit,
            used: 0,
            over: false,
        }
    }

    /// Decodes one embedded image through `decode` and charges its decoded bytes, plus `held`:
    /// what decoding it holds besides the image it returns, every mip of a KTX2 (APIPE-45).
    /// `held` is charged first, so a scene whose KTX2 levels alone pass the budget decodes
    /// nothing more. Refuses without decoding once the scene is over.
    pub(crate) fn decode(
        &mut self,
        held: u64,
        decode: impl FnOnce() -> Result<crate::ir::TextureIr, AssetError>,
    ) -> Result<crate::ir::TextureIr, AssetError> {
        if self.over {
            return Err(self.error());
        }
        self.used = self.used.saturating_add(held);
        if self.used > self.limit {
            self.over = true;
            return Err(self.error());
        }
        let texture = decode()?;
        self.used = self.used.saturating_add(decoded_bytes(&texture));
        if self.used > self.limit {
            self.over = true;
            return Err(self.error());
        }
        Ok(texture)
    }

    /// The scene's verdict: an error when its embedded images went over the budget.
    pub(crate) fn check(&self) -> Result<(), AssetError> {
        if self.over {
            return Err(self.error());
        }
        Ok(())
    }

    fn error(&self) -> AssetError {
        AssetError::Texture(format!(
            "the scene's embedded images decode to more than {} bytes in all (APIPE-24)",
            self.limit
        ))
    }
}

#[cfg(all(test, import))]
mod tests {
    use super::*;

    /// APIPE-51: the sRGB tables are the transfer function correctly rounded (checked against an
    /// f64 evaluation to within one f32 step, since the f64 `powf` is itself not exact), the
    /// encode inverts the decode on every code and rises with its input, and the tables'
    /// bytes are pinned.
    #[test]
    fn srgb_tables_hold() {
        let f64_decode = |s: f64| {
            if s <= 0.040_45 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        // Exact, not within a step: no f64 value here lies close enough to an f32 rounding
        // or ceiling boundary for f64's error to move it (the review of #1026, C3).
        for (k, &bits) in SRGB_DECODE_BITS.iter().enumerate() {
            let want = f64_decode(k as f64 / 255.0) as f32;
            assert_eq!(bits, want.to_bits(), "decode {k}");
        }
        for (k, &bits) in SRGB_ENCODE_THRESHOLD_BITS.iter().enumerate() {
            let boundary = f64_decode((k as f64 + 0.5) / 255.0);
            let nearest = boundary as f32;
            let want = if f64::from(nearest) < boundary {
                nearest.next_up()
            } else {
                nearest
            };
            assert_eq!(bits, want.to_bits(), "threshold {k}");
            assert!(f64::from(f32::from_bits(bits)) >= boundary, "threshold {k}");
            assert!(
                f64::from(f32::from_bits(bits).next_down()) < boundary,
                "threshold {k}"
            );
        }
        for table in [&SRGB_DECODE_BITS[..], &SRGB_ENCODE_THRESHOLD_BITS[..]] {
            assert!(table
                .windows(2)
                .all(|w| f32::from_bits(w[0]) < f32::from_bits(w[1])));
        }
        // Each threshold sits between the decodes of the codes either side.
        for (k, &bits) in SRGB_ENCODE_THRESHOLD_BITS.iter().enumerate() {
            let t = f32::from_bits(bits);
            assert!(srgb_decode(k as u8) < t && t <= srgb_decode(k as u8 + 1));
        }
        for code in 0..=255u8 {
            assert_eq!(srgb_encode(srgb_decode(code)), code);
        }
        let mut last = 0;
        for i in 0..=100_000 {
            let code = srgb_encode(i as f32 / 100_000.0);
            assert!(code >= last);
            last = code;
        }
        assert_eq!(
            (srgb_encode(-1.0), srgb_encode(f32::NAN), srgb_encode(2.0)),
            (0, 0, 255)
        );
        assert_eq!(srgb_decode(0), 0.0);
        assert_eq!(srgb_decode(255), 1.0);
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for bits in SRGB_DECODE_BITS.iter().chain(&SRGB_ENCODE_THRESHOLD_BITS) {
            for byte in bits.to_le_bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(
            hash, SRGB_TABLES_HASH,
            "the sRGB tables changed: {hash:#018x}"
        );
    }

    const SRGB_TABLES_HASH: u64 = 0x5604_fc7d_3f7c_ac09;

    #[test]
    fn exr_half_and_float_round_trip() {
        let (w, h) = (5u32, 3u32);
        let rgba: Vec<f32> = (0..w * h * 4).map(|i| i as f32 * 0.37 - 2.0).collect();
        for half in [false, true] {
            let bytes = encode_exr(w, h, &rgba, half).unwrap();
            assert!(is_exr(&bytes));
            let texture = decode_exr(&bytes).unwrap();
            assert_eq!((texture.width, texture.height), (w, h));
            let Pixels::RgbaF32(pixels) = texture.pixels else {
                panic!("float pixels")
            };
            let tol = if half { 0.01 } else { 0.0 };
            for (a, b) in pixels.iter().zip(&rgba) {
                assert!((a - b).abs() <= tol * b.abs().max(1.0), "{a} vs {b}");
            }
        }
        assert!(decode_exr(b"\x76\x2f\x31\x01garbage").is_err());
        assert!(decode_exr(&[]).is_err());
    }

    #[test]
    fn png_textures_decode_and_srgb_round_trips() {
        let png = crate::encode_png(2, 1, &[255, 0, 0, 255, 0, 128, 0, 64]).unwrap();
        let texture = decode_png_texture(&png).unwrap();
        assert_eq!(
            texture.pixels,
            Pixels::Rgba8(vec![255, 0, 0, 255, 0, 128, 0, 64])
        );
        assert!(texture.srgb);
        for v in 0..=255u8 {
            assert_eq!(srgb_encode(srgb_decode(v)), v);
        }
    }
}
