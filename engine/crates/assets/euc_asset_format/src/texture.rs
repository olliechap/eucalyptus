//! The cooked texture format, `MTEX`: [`TextureFormat`], [`TextureUsage`] and
//! [`CookedTexture`], with readers that decode each level to RGBA8 or half-float RGBA. The cook
//! (`euc_asset_pipeline`) writes it.

use crate::bc::{bc4_decode_block, bc6h_decode_block, bc7_decode_block};
use crate::half::f16_to_f32;
use crate::wire::{Reader, Wire, Writer};
use crate::FormatError;

pub(crate) const MTEX_MAGIC: &[u8; 4] = b"MTEX";
pub(crate) const MTEX_VERSION: u16 = 1;

/// The most pixels a cooked texture's top level may have: the cook's own limit on an image
/// (16384 x 16384, `euc_asset_pipeline::MAX_IMAGE_PIXELS`). [`CookedTexture::decode`] refuses
/// a larger one, so no level's size can overflow and no decode asks for more than this many
/// texels (APIPE-31).
pub const MAX_TEXTURE_PIXELS: u64 = 16384 * 16384;

/// Pixel format of a cooked texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureFormat {
    Rgba8,
    Rgba8Srgb,
    Bc7,
    Bc7Srgb,
    /// Two channels (normal X and Y); Z is rebuilt in the shader.
    Bc5,
    /// Half-float RGBA, for HDR sources in uncompressed cooks.
    Rgba16F,
    /// BC6H unsigned float RGB, for HDR sources in block cooks: an eighth of RGBA16F's size.
    /// It has no alpha.
    Bc6h,
}

impl TextureFormat {
    pub(crate) const ALL: [TextureFormat; 7] = [
        TextureFormat::Rgba8,
        TextureFormat::Rgba8Srgb,
        TextureFormat::Bc7,
        TextureFormat::Bc7Srgb,
        TextureFormat::Bc5,
        TextureFormat::Rgba16F,
        TextureFormat::Bc6h,
    ];

    pub fn is_block(self) -> bool {
        matches!(
            self,
            TextureFormat::Bc7 | TextureFormat::Bc7Srgb | TextureFormat::Bc5 | TextureFormat::Bc6h
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TextureFormat::Rgba8 => "rgba8",
            TextureFormat::Rgba8Srgb => "rgba8-srgb",
            TextureFormat::Bc7 => "bc7",
            TextureFormat::Bc7Srgb => "bc7-srgb",
            TextureFormat::Bc5 => "bc5",
            TextureFormat::Rgba16F => "rgba16f",
            TextureFormat::Bc6h => "bc6h",
        }
    }

    /// Bytes one level of `width` x `height` takes; `None` when that does not fit a `usize`.
    pub fn level_bytes(self, width: u32, height: u32) -> Option<usize> {
        let (w, h) = (u64::from(width), u64::from(height));
        let bytes = match self {
            TextureFormat::Rgba8 | TextureFormat::Rgba8Srgb => (w * h).checked_mul(4)?,
            TextureFormat::Rgba16F => (w * h).checked_mul(8)?,
            _ => (w.div_ceil(4) * h.div_ceil(4)).checked_mul(16)?,
        };
        usize::try_from(bytes).ok()
    }
}

/// How an asset's pixels are used, which decides how they are cooked. Append only: the
/// discriminant is the wire value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TextureUsage {
    /// Colour in sRGB: base colour, emissive. BC7 sRGB.
    #[default]
    Color = 0,
    /// A tangent-space normal map. BC5 (X and Y).
    Normal = 1,
    /// Linear data: metallic-roughness, occlusion, masks. BC7 linear.
    Linear = 2,
    /// Data: cooked as RGBA8, linear, one level, never block-compressed, on every target.
    Data = 3,
    /// Exact colour, for pixel art: cooked as RGBA8 sRGB, one level, never block-compressed,
    /// on every target.
    Pixel = 4,
}

impl TextureUsage {
    pub fn as_str(self) -> &'static str {
        match self {
            TextureUsage::Color => "color",
            TextureUsage::Normal => "normal",
            TextureUsage::Linear => "linear",
            TextureUsage::Data => "data",
            TextureUsage::Pixel => "pixel",
        }
    }

    /// Whether 8-bit texels of this usage are sRGB: colour and pixel images.
    pub fn is_srgb(self) -> bool {
        matches!(self, TextureUsage::Color | TextureUsage::Pixel)
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "color" => Some(TextureUsage::Color),
            "normal" => Some(TextureUsage::Normal),
            "linear" => Some(TextureUsage::Linear),
            "data" => Some(TextureUsage::Data),
            "pixel" => Some(TextureUsage::Pixel),
            _ => None,
        }
    }
}

impl Wire for TextureUsage {
    fn put(&self, w: &mut Writer) {
        w.u8(*self as u8);
    }
    fn get(r: &mut Reader<'_>) -> Result<Self, FormatError> {
        match r.u8()? {
            0 => Ok(TextureUsage::Color),
            1 => Ok(TextureUsage::Normal),
            2 => Ok(TextureUsage::Linear),
            3 => Ok(TextureUsage::Data),
            4 => Ok(TextureUsage::Pixel),
            _ => Err(r.err("bad texture usage")),
        }
    }
}

/// A cooked texture: one byte blob per mip level, largest first.
#[derive(Clone, Debug, PartialEq)]
pub struct CookedTexture {
    pub name: String,
    pub format: TextureFormat,
    pub usage: TextureUsage,
    pub width: u32,
    pub height: u32,
    pub mips: Vec<Vec<u8>>,
}

impl CookedTexture {
    pub fn level_size(&self, level: usize) -> (u32, u32) {
        ((self.width >> level).max(1), (self.height >> level).max(1))
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::with_magic(MTEX_MAGIC, MTEX_VERSION);
        w.str(&self.name);
        w.u8(self.format as u8);
        w.put(&self.usage);
        w.u32(self.width);
        w.u32(self.height);
        w.len(self.mips.len());
        for mip in &self.mips {
            w.blob(mip);
        }
        w.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, FormatError> {
        let (mut r, _) = Reader::with_magic(bytes, MTEX_MAGIC, MTEX_VERSION, "cooked texture")?;
        let name = r.str()?;
        let format = *TextureFormat::ALL
            .get(r.u8()? as usize)
            .ok_or_else(|| r.err("unknown format"))?;
        let usage = r.get()?;
        let width = r.u32()?;
        let height = r.u32()?;
        let levels = r.len(4)?;
        if width == 0 || height == 0 || levels == 0 || levels > 32 {
            return Err(r.err("bad size or level count"));
        }
        if u64::from(width) * u64::from(height) > MAX_TEXTURE_PIXELS {
            return Err(r.err("larger than the cook's limit of 16384 x 16384 pixels"));
        }
        let mut out = Self {
            name,
            format,
            usage,
            width,
            height,
            mips: Vec::with_capacity(levels),
        };
        for level in 0..levels {
            let mip = r.blob()?;
            let (w, h) = out.level_size(level);
            if Some(mip.len()) != format.level_bytes(w, h) {
                return Err(r.err("mip size does not match its format"));
            }
            out.mips.push(mip);
        }
        r.end()?;
        Ok(out)
    }

    /// One level as half-float RGBA (little-endian bit patterns), for the HDR formats: RGBA16F
    /// as stored, BC6H decoded with alpha 1.
    pub fn level_rgba16f(&self, level: usize) -> Result<Vec<u8>, FormatError> {
        let (w, h) = self.level_size(level);
        let data = self
            .mips
            .get(level)
            .ok_or_else(|| FormatError::Texture(format!("no level {level}")))?;
        match self.format {
            TextureFormat::Rgba16F => Ok(data.clone()),
            TextureFormat::Bc6h => {
                let mut out = vec![0u8; texel_bytes(w, h, 8)?];
                let (w, h) = (w as usize, h as usize);
                let bw = w.div_ceil(4);
                for (index, bytes) in data.as_chunks::<16>().0.iter().enumerate() {
                    let texels = bc6h_decode_block(bytes)?;
                    let (bx, by) = (index % bw * 4, index / bw * 4);
                    for (i, texel) in texels.iter().enumerate() {
                        let (x, y) = (bx + i % 4, by + i / 4);
                        if x < w && y < h {
                            let at = (y * w + x) * 8;
                            for (c, half) in texel.iter().chain(&[0x3c00]).enumerate() {
                                out[at + c * 2..at + c * 2 + 2]
                                    .copy_from_slice(&half.to_le_bytes());
                            }
                        }
                    }
                }
                Ok(out)
            }
            other => Err(FormatError::Texture(format!(
                "{} is not a half-float format",
                other.as_str()
            ))),
        }
    }

    /// One level as 8-bit RGBA. BC5 gives X, Y, rebuilt Z and alpha 255; RGBA16F and BC6H are
    /// clamped.
    pub fn level_rgba8(&self, level: usize) -> Result<Vec<u8>, FormatError> {
        let (w, h) = self.level_size(level);
        let data = self
            .mips
            .get(level)
            .ok_or_else(|| FormatError::Texture(format!("no level {level}")))?;
        match self.format {
            TextureFormat::Rgba8 | TextureFormat::Rgba8Srgb => Ok(data.clone()),
            TextureFormat::Rgba16F | TextureFormat::Bc6h => Ok(self
                .level_rgba16f(level)?
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| {
                    let v = f16_to_f32(u16::from_le_bytes([c[0], c[1]]));
                    (v.clamp(0.0, 1.0) * 255.0).round() as u8
                })
                .collect()),
            TextureFormat::Bc7 | TextureFormat::Bc7Srgb => {
                decode_blocks(data, w, h, |b| bc7_decode_block(b.try_into().expect("16")))
            }
            TextureFormat::Bc5 => decode_blocks(data, w, h, |b| {
                let x = bc4_decode_block(b[..8].try_into().expect("8"));
                let y = bc4_decode_block(b[8..].try_into().expect("8"));
                Ok(std::array::from_fn(|i| {
                    let nx = f32::from(x[i]) / 127.5 - 1.0;
                    let ny = f32::from(y[i]) / 127.5 - 1.0;
                    let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
                    [x[i], y[i], ((nz * 0.5 + 0.5) * 255.0).round() as u8, 255]
                }))
            }),
        }
    }
}

/// Bytes of `width` x `height` texels of `per` bytes each, refused past
/// [`MAX_TEXTURE_PIXELS`]: a texture built in code is not checked by `decode` (APIPE-31).
fn texel_bytes(width: u32, height: u32, per: u64) -> Result<usize, FormatError> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_TEXTURE_PIXELS {
        return Err(FormatError::Texture(format!(
            "{width} x {height} is larger than {MAX_TEXTURE_PIXELS} pixels"
        )));
    }
    usize::try_from(pixels * per)
        .map_err(|_| FormatError::Texture(format!("{width} x {height} does not fit in memory")))
}

fn decode_blocks(
    data: &[u8],
    width: u32,
    height: u32,
    block: impl Fn(&[u8]) -> Result<[[u8; 4]; 16], FormatError>,
) -> Result<Vec<u8>, FormatError> {
    let blocks = u64::from(width).div_ceil(4) * u64::from(height).div_ceil(4);
    if blocks.checked_mul(16) != Some(data.len() as u64) {
        return Err(FormatError::Texture("block data size".into()));
    }
    let mut out = vec![0u8; texel_bytes(width, height, 4)?];
    let (w, h) = (width as usize, height as usize);
    let bw = w.div_ceil(4);
    for (index, bytes) in data.as_chunks::<16>().0.iter().enumerate() {
        let texels = block(bytes)?;
        let (bx, by) = (index % bw * 4, index / bw * 4);
        for (i, texel) in texels.iter().enumerate() {
            let (x, y) = (bx + i % 4, by + i / 4);
            if x < w && y < h {
                out[(y * w + x) * 4..][..4].copy_from_slice(texel);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mtex_round_trips_and_checks_its_levels() {
        let texture = CookedTexture {
            name: "t".into(),
            format: TextureFormat::Rgba8Srgb,
            usage: TextureUsage::Pixel,
            width: 2,
            height: 1,
            mips: vec![vec![1, 2, 3, 4, 5, 6, 7, 8], vec![9, 10, 11, 12]],
        };
        let bytes = texture.encode();
        assert_eq!(&bytes[..4], MTEX_MAGIC);
        assert_eq!(CookedTexture::decode(&bytes).unwrap(), texture);
        assert_eq!(texture.level_rgba8(1).unwrap(), [9, 10, 11, 12]);
        assert!(matches!(
            texture.level_rgba8(2),
            Err(FormatError::Texture(_))
        ));
        assert!(matches!(
            texture.level_rgba16f(0),
            Err(FormatError::Texture(_))
        ));
        let mut short = texture.clone();
        short.mips[0].pop();
        assert!(matches!(
            CookedTexture::decode(&short.encode()),
            Err(FormatError::Format(_))
        ));
    }

    /// A header whose level sizes overflow, with one empty level: refused in a debug build and
    /// a release build alike, never panicked on or read as a level of 0 bytes (APIPE-25).
    #[test]
    fn a_texture_too_large_to_size_is_refused() {
        for format in TextureFormat::ALL {
            for side in [1u32 << 31, u32::MAX] {
                let texture = CookedTexture {
                    name: "huge".into(),
                    format,
                    usage: TextureUsage::Color,
                    width: side,
                    height: side,
                    mips: vec![Vec::new()],
                };
                let err = CookedTexture::decode(&texture.encode()).unwrap_err();
                assert!(
                    err.to_string().contains("larger than the cook's limit"),
                    "{format:?} {side}: {err}"
                );
                // Built in code, it is not decoded. Reading a level gives back the stored
                // bytes (none here) for a stored format, and refuses a block format before
                // it allocates.
                let none = |read: Result<Vec<u8>, FormatError>| match read {
                    Ok(bytes) => bytes.is_empty() && !format.is_block(),
                    Err(_) => true,
                };
                assert!(none(texture.level_rgba8(0)), "{format:?} {side}");
                assert!(none(texture.level_rgba16f(0)), "{format:?} {side}");
            }
            assert_eq!(format.level_bytes(u32::MAX, u32::MAX), None, "{format:?}");
        }
        // At the cook's limit the size is checked against the level; one pixel over, the
        // header is refused first.
        let at_limit = |width: u32, height: u32| {
            let texture = CookedTexture {
                name: "edge".into(),
                format: TextureFormat::Bc7,
                usage: TextureUsage::Color,
                width,
                height,
                mips: vec![Vec::new()],
            };
            CookedTexture::decode(&texture.encode())
                .unwrap_err()
                .to_string()
        };
        assert_eq!(16384 * 16384, MAX_TEXTURE_PIXELS);
        assert!(at_limit(16384, 16384).contains("mip size does not match"));
        assert!(at_limit(1 << 28, 1).contains("mip size does not match"));
        assert!(at_limit(16385, 16384).contains("larger than the cook's limit"));
        assert!(at_limit((1 << 28) + 1, 1).contains("larger than the cook's limit"));
    }

    #[test]
    fn texture_usage_wire_round_trip() {
        for (value, usage) in [
            (0u8, TextureUsage::Color),
            (1, TextureUsage::Normal),
            (2, TextureUsage::Linear),
            (3, TextureUsage::Data),
            (4, TextureUsage::Pixel),
        ] {
            let mut w = Writer::default();
            usage.put(&mut w);
            let bytes = w.finish();
            assert_eq!(bytes, [value]);
            let mut r = Reader::new(&bytes, "usage");
            assert_eq!(TextureUsage::get(&mut r).unwrap(), usage);
            assert_eq!(TextureUsage::parse(usage.as_str()), Some(usage));
        }
    }
}
