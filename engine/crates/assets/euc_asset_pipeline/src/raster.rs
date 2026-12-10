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

/// Linear 0..1 to an sRGB byte.
pub fn srgb_encode(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// An sRGB byte to linear 0..1.
pub fn srgb_decode(v: u8) -> f32 {
    let s = f32::from(v) / 255.0;
    if s <= 0.040_45 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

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
