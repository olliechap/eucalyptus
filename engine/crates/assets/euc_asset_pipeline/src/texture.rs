//! Texture cooking: mip chains, BC7 (mode 6) for colour and linear data, BC5 for normal
//! maps, BC6H (unsigned, mode 11) for HDR sources, an uncompressed fallback, and the cooked
//! `MTEX` format. Decoders for BC7 mode 6, BC6H mode 11 and BC5 are here too, so tests and
//! previews can measure the error.

use crate::codec::{f16_to_f32, f32_to_f16, Reader, Writer};
use crate::ir::{Pixels, TextureIr, TextureUsage};
use crate::raster::{srgb_decode, srgb_encode};
use crate::AssetError;

/// The texture processor's version. Bump it on any change to cooked texture bytes.
pub const TEXTURE_PROCESSOR_VERSION: u32 = 3;

const MTEX_MAGIC: &[u8; 4] = b"MTEX";
const MTEX_VERSION: u16 = 1;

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
    const ALL: [TextureFormat; 7] = [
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

    /// Bytes one level of `width` x `height` takes.
    pub fn level_bytes(self, width: u32, height: u32) -> usize {
        let (w, h) = (width as usize, height as usize);
        match self {
            TextureFormat::Rgba8 | TextureFormat::Rgba8Srgb => w * h * 4,
            TextureFormat::Rgba16F => w * h * 8,
            _ => w.div_ceil(4) * h.div_ceil(4) * 16,
        }
    }
}

/// Whether a cook target wants block compression.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Compression {
    /// RGBA8 (or RGBA16F for HDR): fast to cook, for the editor.
    #[default]
    Uncompressed,
    /// BC7 for colour and linear data, BC5 for normal maps, BC6H for HDR.
    Block,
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

    pub fn decode(bytes: &[u8]) -> Result<Self, AssetError> {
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
            if mip.len() != format.level_bytes(w, h) {
                return Err(r.err("mip size does not match its format"));
            }
            out.mips.push(mip);
        }
        r.end()?;
        Ok(out)
    }

    /// One level as half-float RGBA (little-endian bit patterns), for the HDR formats: RGBA16F
    /// as stored, BC6H decoded with alpha 1.
    pub fn level_rgba16f(&self, level: usize) -> Result<Vec<u8>, AssetError> {
        let (w, h) = self.level_size(level);
        let data = self
            .mips
            .get(level)
            .ok_or_else(|| AssetError::Texture(format!("no level {level}")))?;
        match self.format {
            TextureFormat::Rgba16F => Ok(data.clone()),
            TextureFormat::Bc6h => {
                let (w, h) = (w as usize, h as usize);
                let bw = w.div_ceil(4);
                let mut out = vec![0u8; w * h * 8];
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
            other => Err(AssetError::Texture(format!(
                "{} is not a half-float format",
                other.as_str()
            ))),
        }
    }

    /// One level as 8-bit RGBA. BC5 gives X, Y, rebuilt Z and alpha 255; RGBA16F and BC6H are
    /// clamped.
    pub fn level_rgba8(&self, level: usize) -> Result<Vec<u8>, AssetError> {
        let (w, h) = self.level_size(level);
        let data = self
            .mips
            .get(level)
            .ok_or_else(|| AssetError::Texture(format!("no level {level}")))?;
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

fn decode_blocks(
    data: &[u8],
    width: u32,
    height: u32,
    block: impl Fn(&[u8]) -> Result<[[u8; 4]; 16], AssetError>,
) -> Result<Vec<u8>, AssetError> {
    let (w, h) = (width as usize, height as usize);
    let bw = w.div_ceil(4);
    if data.len() != bw * h.div_ceil(4) * 16 {
        return Err(AssetError::Texture("block data size".into()));
    }
    let mut out = vec![0u8; w * h * 4];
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

/// Builds mips and encodes every level for `usage` and `compression`. HDR sources cook to
/// RGBA16F uncompressed and BC6H in block cooks. BC6H has no alpha and no negative values, so
/// an HDR source that uses either, or a float normal map, stays RGBA16F in a block cook too.
/// A data image keeps its authored bytes: one level of linear RGBA8 whatever the target asks.
pub fn cook_texture(
    texture: &TextureIr,
    usage: TextureUsage,
    compression: Compression,
    mips: bool,
) -> Result<CookedTexture, AssetError> {
    texture.validate()?;
    if matches!(usage, TextureUsage::Data | TextureUsage::Pixel) {
        let Pixels::Rgba8(texels) = &texture.pixels else {
            return Err(AssetError::Texture(format!(
                "{}: a {} image must be 8-bit, not HDR",
                texture.name,
                usage.as_str()
            )));
        };
        return Ok(CookedTexture {
            name: texture.name.clone(),
            format: if usage == TextureUsage::Pixel {
                TextureFormat::Rgba8Srgb
            } else {
                TextureFormat::Rgba8
            },
            usage,
            width: texture.width,
            height: texture.height,
            mips: vec![texels.clone()],
        });
    }
    let hdr = texture.is_hdr();
    // Filter in linear float.
    let mut level: Vec<[f32; 4]> = match &texture.pixels {
        Pixels::Rgba8(p) => p
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                let lin = |v: u8| {
                    if usage == TextureUsage::Color {
                        srgb_decode(v)
                    } else {
                        f32::from(v) / 255.0
                    }
                };
                [lin(c[0]), lin(c[1]), lin(c[2]), f32::from(c[3]) / 255.0]
            })
            .collect(),
        Pixels::RgbaF32(p) => p
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| [c[0], c[1], c[2], c[3]])
            .collect(),
    };
    let bc6h_safe = usage != TextureUsage::Normal
        && level
            .iter()
            .all(|p| p[3] == 1.0 && p[..3].iter().all(|c| !c.is_finite() || *c >= 0.0));
    let format = match (hdr, usage, compression) {
        (true, _, Compression::Block) if bc6h_safe => TextureFormat::Bc6h,
        (true, _, _) => TextureFormat::Rgba16F,
        (_, TextureUsage::Color, Compression::Uncompressed) => TextureFormat::Rgba8Srgb,
        (_, TextureUsage::Color, Compression::Block) => TextureFormat::Bc7Srgb,
        (_, TextureUsage::Linear, Compression::Uncompressed) => TextureFormat::Rgba8,
        (_, TextureUsage::Linear, Compression::Block) => TextureFormat::Bc7,
        (_, TextureUsage::Normal, Compression::Uncompressed) => TextureFormat::Rgba8,
        (_, TextureUsage::Normal, Compression::Block) => TextureFormat::Bc5,
        (_, TextureUsage::Data | TextureUsage::Pixel, _) => {
            unreachable!("data and pixel images return above")
        }
    };
    let (mut w, mut h) = (texture.width, texture.height);
    let mut out = CookedTexture {
        name: texture.name.clone(),
        format,
        usage,
        width: w,
        height: h,
        mips: Vec::new(),
    };
    loop {
        out.mips.push(encode_level(
            &level,
            w,
            h,
            format,
            usage == TextureUsage::Color,
        ));
        if !mips || (w == 1 && h == 1) {
            break;
        }
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        level = downsample(&level, w, h, nw, nh, usage == TextureUsage::Normal);
        (w, h) = (nw, nh);
    }
    Ok(out)
}

fn downsample(src: &[[f32; 4]], w: u32, h: u32, nw: u32, nh: u32, normal: bool) -> Vec<[f32; 4]> {
    let (w, h) = (w as usize, h as usize);
    let mut out = Vec::with_capacity(nw as usize * nh as usize);
    for y in 0..nh as usize {
        for x in 0..nw as usize {
            let mut sum = [0.0f32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let sx = (x * 2 + dx).min(w - 1);
                let sy = (y * 2 + dy).min(h - 1);
                let p = src[sy * w + sx];
                for c in 0..4 {
                    sum[c] += p[c] * 0.25;
                }
            }
            if normal {
                let v = [sum[0] * 2.0 - 1.0, sum[1] * 2.0 - 1.0, sum[2] * 2.0 - 1.0];
                let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                if len > 1e-6 {
                    for c in 0..3 {
                        sum[c] = v[c] / len * 0.5 + 0.5;
                    }
                }
            }
            out.push(sum);
        }
    }
    out
}

fn encode_level(level: &[[f32; 4]], w: u32, h: u32, format: TextureFormat, srgb: bool) -> Vec<u8> {
    let to8 = |p: &[f32; 4]| -> [u8; 4] {
        let enc = |v: f32| {
            if srgb {
                srgb_encode(v)
            } else {
                (v.clamp(0.0, 1.0) * 255.0).round() as u8
            }
        };
        [
            enc(p[0]),
            enc(p[1]),
            enc(p[2]),
            (p[3].clamp(0.0, 1.0) * 255.0).round() as u8,
        ]
    };
    match format {
        TextureFormat::Rgba16F => level
            .iter()
            .flat_map(|p| p.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()))
            .collect(),
        TextureFormat::Rgba8 | TextureFormat::Rgba8Srgb => level.iter().flat_map(to8).collect(),
        TextureFormat::Bc6h => {
            let (w, h) = (w as usize, h as usize);
            let mut out = Vec::with_capacity(format.level_bytes(w as u32, h as u32));
            for by in 0..h.div_ceil(4) {
                for bx in 0..w.div_ceil(4) {
                    let texels: [[f32; 3]; 16] = std::array::from_fn(|i| {
                        let x = (bx * 4 + i % 4).min(w - 1);
                        let y = (by * 4 + i / 4).min(h - 1);
                        let p = level[y * w + x];
                        [p[0], p[1], p[2]]
                    });
                    out.extend(bc6h_encode_block(&texels));
                }
            }
            out
        }
        TextureFormat::Bc7 | TextureFormat::Bc7Srgb | TextureFormat::Bc5 => {
            let rgba8: Vec<[u8; 4]> = level.iter().map(to8).collect();
            let (w, h) = (w as usize, h as usize);
            let mut out = Vec::with_capacity(format.level_bytes(w as u32, h as u32));
            for by in 0..h.div_ceil(4) {
                for bx in 0..w.div_ceil(4) {
                    let texels: [[u8; 4]; 16] = std::array::from_fn(|i| {
                        let x = (bx * 4 + i % 4).min(w - 1);
                        let y = (by * 4 + i / 4).min(h - 1);
                        rgba8[y * w + x]
                    });
                    if format == TextureFormat::Bc5 {
                        out.extend(bc4_encode_block(&texels.map(|t| t[0])));
                        out.extend(bc4_encode_block(&texels.map(|t| t[1])));
                    } else {
                        out.extend(bc7_encode_block(&texels));
                    }
                }
            }
            out
        }
    }
}

// --- BC7 mode 6 ---

const BC7_WEIGHTS4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

fn bc7_palette(a: [u8; 4], b: [u8; 4]) -> [[u8; 4]; 16] {
    std::array::from_fn(|k| {
        let w = BC7_WEIGHTS4[k];
        std::array::from_fn(|c| {
            (((64 - w) * u32::from(a[c]) + w * u32::from(b[c]) + 32) >> 6) as u8
        })
    })
}

fn texel_error(p: &[u8; 4], q: &[u8; 4]) -> u32 {
    (0..4)
        .map(|c| {
            let d = i32::from(p[c]) - i32::from(q[c]);
            (d * d) as u32
        })
        .sum()
}

struct Bc7Fit {
    error: u32,
    q: [[u8; 4]; 2],
    p: [u8; 2],
    indices: [u8; 16],
}

/// Quantises float endpoints with each p-bit pair and picks the best indices.
fn bc7_fit(texels: &[[u8; 4]; 16], e0: [f32; 4], e1: [f32; 4]) -> Bc7Fit {
    let mut best = Bc7Fit {
        error: u32::MAX,
        q: [[0; 4]; 2],
        p: [0; 2],
        indices: [0; 16],
    };
    for p0 in 0..2u8 {
        for p1 in 0..2u8 {
            let quant = |e: [f32; 4], p: u8| -> [u8; 4] {
                e.map(|v| ((v - f32::from(p)) / 2.0).round().clamp(0.0, 127.0) as u8)
            };
            let (q0, q1) = (quant(e0, p0), quant(e1, p1));
            let a = q0.map(|v| (v << 1) | p0);
            let b = q1.map(|v| (v << 1) | p1);
            let palette = bc7_palette(a, b);
            let mut error = 0;
            let mut indices = [0u8; 16];
            for (i, t) in texels.iter().enumerate() {
                let (k, e) = palette
                    .iter()
                    .enumerate()
                    .map(|(k, p)| (k, texel_error(t, p)))
                    .min_by_key(|(_, e)| *e)
                    .expect("16 entries");
                indices[i] = k as u8;
                error += e;
            }
            if error < best.error {
                best = Bc7Fit {
                    error,
                    q: [q0, q1],
                    p: [p0, p1],
                    indices,
                };
            }
        }
    }
    best
}

/// Encodes one 4x4 block (row-major RGBA8) as BC7 mode 6.
pub fn bc7_encode_block(texels: &[[u8; 4]; 16]) -> [u8; 16] {
    let px: Vec<[f32; 4]> = texels.iter().map(|t| t.map(f32::from)).collect();
    let mut mean = [0.0f32; 4];
    for p in &px {
        for c in 0..4 {
            mean[c] += p[c] / 16.0;
        }
    }
    let mut cov = [[0.0f32; 4]; 4];
    for p in &px {
        let d: [f32; 4] = std::array::from_fn(|c| p[c] - mean[c]);
        for i in 0..4 {
            for j in 0..4 {
                cov[i][j] += d[i] * d[j];
            }
        }
    }
    let mut axis = [1.0f32, 1.0, 1.0, 1.0];
    for _ in 0..8 {
        let next: [f32; 4] = std::array::from_fn(|i| (0..4).map(|j| cov[i][j] * axis[j]).sum());
        let len = next.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len < 1e-12 {
            break;
        }
        axis = next.map(|v| v / len);
    }
    let (mut tmin, mut tmax) = (f32::MAX, f32::MIN);
    for p in &px {
        let t: f32 = (0..4).map(|c| (p[c] - mean[c]) * axis[c]).sum();
        tmin = tmin.min(t);
        tmax = tmax.max(t);
    }
    let mut e0: [f32; 4] = std::array::from_fn(|c| mean[c] + axis[c] * tmin);
    let mut e1: [f32; 4] = std::array::from_fn(|c| mean[c] + axis[c] * tmax);
    let mut best = bc7_fit(texels, e0, e1);
    // Least-squares refinement of the endpoints for the chosen indices.
    for _ in 0..2 {
        if best.error == 0 {
            break;
        }
        let (mut aa, mut ab, mut bb) = (0.0f32, 0.0f32, 0.0f32);
        let mut ax = [0.0f32; 4];
        let mut bx = [0.0f32; 4];
        for (i, p) in px.iter().enumerate() {
            let w = BC7_WEIGHTS4[best.indices[i] as usize] as f32 / 64.0;
            let u = 1.0 - w;
            aa += u * u;
            ab += u * w;
            bb += w * w;
            for c in 0..4 {
                ax[c] += u * p[c];
                bx[c] += w * p[c];
            }
        }
        let det = aa * bb - ab * ab;
        if det.abs() < 1e-6 {
            break;
        }
        e0 = std::array::from_fn(|c| ((bb * ax[c] - ab * bx[c]) / det).clamp(0.0, 255.0));
        e1 = std::array::from_fn(|c| ((aa * bx[c] - ab * ax[c]) / det).clamp(0.0, 255.0));
        let fit = bc7_fit(texels, e0, e1);
        if fit.error < best.error {
            best = fit;
        } else {
            break;
        }
    }
    // The anchor (texel 0) index must have its top bit clear.
    if best.indices[0] >= 8 {
        best.q.swap(0, 1);
        best.p.swap(0, 1);
        for i in &mut best.indices {
            *i = 15 - *i;
        }
    }
    let mut bits = BitWriter::default();
    bits.put(1 << 6, 7);
    for c in 0..4 {
        bits.put(u32::from(best.q[0][c]), 7);
        bits.put(u32::from(best.q[1][c]), 7);
    }
    bits.put(u32::from(best.p[0]), 1);
    bits.put(u32::from(best.p[1]), 1);
    for (i, index) in best.indices.iter().enumerate() {
        bits.put(u32::from(*index), if i == 0 { 3 } else { 4 });
    }
    bits.value.to_le_bytes()
}

/// Decodes a BC7 block. Only mode 6 (what [`bc7_encode_block`] writes) is supported.
pub fn bc7_decode_block(block: &[u8; 16]) -> Result<[[u8; 4]; 16], AssetError> {
    let mode = block[0].trailing_zeros();
    if mode != 6 {
        return Err(AssetError::Texture(format!(
            "BC7 mode {mode} blocks are not decoded; only mode 6 is"
        )));
    }
    let mut bits = BitReader {
        value: u128::from_le_bytes(*block),
        at: 7,
    };
    let mut q = [[0u8; 4]; 2];
    let (q0, q1) = q.split_at_mut(1);
    for (e0, e1) in q0[0].iter_mut().zip(q1[0].iter_mut()) {
        *e0 = bits.get(7) as u8;
        *e1 = bits.get(7) as u8;
    }
    let p = [bits.get(1) as u8, bits.get(1) as u8];
    let a = q[0].map(|v| (v << 1) | p[0]);
    let b = q[1].map(|v| (v << 1) | p[1]);
    let palette = bc7_palette(a, b);
    Ok(std::array::from_fn(|i| {
        palette[bits.get(if i == 0 { 3 } else { 4 }) as usize]
    }))
}

#[derive(Default)]
struct BitWriter {
    value: u128,
    at: u32,
}

impl BitWriter {
    fn put(&mut self, v: u32, n: u32) {
        self.value |= u128::from(v & ((1 << n) - 1)) << self.at;
        self.at += n;
    }
}

struct BitReader {
    value: u128,
    at: u32,
}

impl BitReader {
    fn get(&mut self, n: u32) -> u32 {
        let v = ((self.value >> self.at) & ((1u128 << n) - 1)) as u32;
        self.at += n;
        v
    }
}

// --- BC6H unsigned, mode 11 ---
//
// Mode 11 (mode bits `00011`) is one region with 10-bit endpoints and 4-bit indices, no
// partitions and no endpoint deltas: bits 0-4 the mode, then red, green and blue of the first
// endpoint and of the second, 10 bits each, then the 16 indices from bit 65 (the first texel's
// index has 3 bits; its top bit is 0). Interpolation runs on the half-float bit patterns, so
// the fit happens there too, which is close to log space.

/// The half-float bit pattern a cook stores for `v`: negative and NaN become 0, and anything
/// past the largest finite half becomes it.
fn bc6h_half(v: f32) -> u16 {
    if v.is_nan() || v <= 0.0 {
        return 0;
    }
    f32_to_f16(v).min(0x7bff)
}

/// A 10-bit endpoint widened to the 16-bit interpolation range.
fn bc6h_unquantize(q: u32) -> u32 {
    match q {
        0 => 0,
        1023 => 0xffff,
        _ => ((q << 16) + 0x8000) >> 10,
    }
}

/// The nearest 10-bit endpoint to `t` in the interpolation range.
fn bc6h_quantize(t: f32) -> u32 {
    let guess = ((t - 32.0) / 64.0).round().clamp(0.0, 1023.0) as u32;
    (guess.saturating_sub(1)..=(guess + 1).min(1023))
        .min_by_key(|q| (bc6h_unquantize(*q) as f32 - t).abs().to_bits())
        .unwrap_or(guess)
}

/// The half bit patterns of the 16 palette entries between two quantised endpoints.
fn bc6h_palette(a: [u32; 3], b: [u32; 3]) -> [[u16; 3]; 16] {
    std::array::from_fn(|k| {
        let w = BC7_WEIGHTS4[k];
        std::array::from_fn(|c| {
            let (a, b) = (bc6h_unquantize(a[c]), bc6h_unquantize(b[c]));
            let v = ((64 - w) * a + w * b + 32) >> 6;
            ((v * 31) >> 6) as u16
        })
    })
}

fn bc6h_error(p: &[u16; 3], q: &[u16; 3]) -> u64 {
    (0..3)
        .map(|c| {
            let d = i64::from(p[c]) - i64::from(q[c]);
            (d * d) as u64
        })
        .sum()
}

/// Indices and total error for quantised endpoints `a` and `b`.
fn bc6h_indices(halves: &[[u16; 3]; 16], a: [u32; 3], b: [u32; 3]) -> ([u8; 16], u64) {
    let palette = bc6h_palette(a, b);
    let mut indices = [0u8; 16];
    let mut total = 0;
    for (i, texel) in halves.iter().enumerate() {
        let (k, e) = palette
            .iter()
            .enumerate()
            .map(|(k, p)| (k, bc6h_error(texel, p)))
            .min_by_key(|(_, e)| *e)
            .expect("16 entries");
        indices[i] = k as u8;
        total += e;
    }
    (indices, total)
}

/// Encodes one 4x4 block of linear RGB (row-major) as BC6H unsigned, mode 11. The same texels
/// always give the same bytes.
pub fn bc6h_encode_block(texels: &[[f32; 3]; 16]) -> [u8; 16] {
    let halves: [[u16; 3]; 16] = texels.map(|t| t.map(bc6h_half));
    // The interpolation range is the half pattern scaled by 64/31.
    let points: [[f32; 3]; 16] = halves.map(|h| h.map(|v| f32::from(v) * 64.0 / 31.0));
    let mean: [f32; 3] = std::array::from_fn(|c| points.iter().map(|p| p[c]).sum::<f32>() / 16.0);
    let mut cov = [[0.0f32; 3]; 3];
    for p in &points {
        for i in 0..3 {
            for j in 0..3 {
                cov[i][j] += (p[i] - mean[i]) * (p[j] - mean[j]);
            }
        }
    }
    // The principal axis by power iteration, from the grey diagonal.
    let mut axis = [1.0f32; 3];
    for _ in 0..8 {
        let next: [f32; 3] = std::array::from_fn(|i| (0..3).map(|j| cov[i][j] * axis[j]).sum());
        let len = next.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len < 1e-12 {
            break;
        }
        axis = next.map(|v| v / len);
    }
    let along = |p: &[f32; 3]| (0..3).map(|c| (p[c] - mean[c]) * axis[c]).sum::<f32>();
    let (lo, hi) = points.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
        (lo.min(along(p)), hi.max(along(p)))
    });
    let at = |s: f32| -> [f32; 3] { std::array::from_fn(|c| mean[c] + axis[c] * s) };
    let boxed = |f: fn(f32, f32) -> f32, start: f32| -> [f32; 3] {
        std::array::from_fn(|c| points.iter().map(|p| p[c]).fold(start, f))
    };
    // The principal axis, two insets of it, and the four diagonals of the bounding box.
    let (low, high) = (boxed(f32::min, f32::MAX), boxed(f32::max, f32::MIN));
    let corner = |mask: usize, flip: bool| -> [f32; 3] {
        std::array::from_fn(|c| {
            if (mask >> c & 1 == 1) != flip {
                high[c]
            } else {
                low[c]
            }
        })
    };
    let mut candidates = vec![
        (at(lo), at(hi)),
        (at(lo * 0.94), at(hi * 0.94)),
        (at(lo * 0.85), at(hi * 0.85)),
    ];
    candidates.extend((0..4).map(|mask| (corner(mask, false), corner(mask, true))));
    let quantize = |e: [f32; 3]| e.map(|v| bc6h_quantize(v.clamp(0.0, 65535.0)));
    let (mut a, mut b, mut indices, mut best) = ([0; 3], [0; 3], [0u8; 16], u64::MAX);
    for (e0, e1) in candidates.iter().copied() {
        let (qa, qb) = (quantize(e0), quantize(e1));
        let (fit, error) = bc6h_indices(&halves, qa, qb);
        if error < best {
            (a, b, indices, best) = (qa, qb, fit, error);
        }
    }
    // Least squares: the endpoints that best fit the chosen indices, then indices again.
    for _ in 0..2 {
        let (mut aa, mut ab, mut bb) = (0.0f32, 0.0f32, 0.0f32);
        let (mut ax, mut bx) = ([0.0f32; 3], [0.0f32; 3]);
        for (i, p) in points.iter().enumerate() {
            let w = BC7_WEIGHTS4[indices[i] as usize] as f32 / 64.0;
            let (u, v) = (1.0 - w, w);
            aa += u * u;
            ab += u * v;
            bb += v * v;
            for c in 0..3 {
                ax[c] += u * p[c];
                bx[c] += v * p[c];
            }
        }
        let det = aa * bb - ab * ab;
        if det.abs() < 1e-6 {
            break;
        }
        let e0: [f32; 3] = std::array::from_fn(|c| (ax[c] * bb - bx[c] * ab) / det);
        let e1: [f32; 3] = std::array::from_fn(|c| (bx[c] * aa - ax[c] * ab) / det);
        let (qa, qb) = (quantize(e0), quantize(e1));
        let (fit, error) = bc6h_indices(&halves, qa, qb);
        if error >= best {
            break;
        }
        (a, b, indices, best) = (qa, qb, fit, error);
    }
    // Endpoint quantisation costs up to half a 10-bit step; nudging each endpoint channel a
    // step or two either way, while that lowers the block's error, wins most of it back.
    for _ in 0..4 {
        let mut improved = false;
        for side in 0..2 {
            for c in 0..3 {
                for delta in [-2i32, -1, 1, 2] {
                    let (mut ta, mut tb) = (a, b);
                    let slot = if side == 0 { &mut ta[c] } else { &mut tb[c] };
                    let moved = *slot as i32 + delta;
                    if !(0..=1023).contains(&moved) {
                        continue;
                    }
                    *slot = moved as u32;
                    let (fit, error) = bc6h_indices(&halves, ta, tb);
                    if error < best {
                        (a, b, indices, best) = (ta, tb, fit, error);
                        improved = true;
                    }
                }
            }
        }
        if !improved {
            break;
        }
    }
    // The first texel's index has no top bit: swap the endpoints if it would need one.
    if indices[0] >= 8 {
        std::mem::swap(&mut a, &mut b);
        indices = indices.map(|k| 15 - k);
    }
    let mut bits = BitWriter::default();
    bits.put(0b00011, 5);
    for c in a.iter().chain(&b) {
        bits.put(*c, 10);
    }
    bits.put(u32::from(indices[0]), 3);
    for k in &indices[1..] {
        bits.put(u32::from(*k), 4);
    }
    bits.value.to_le_bytes()
}

/// Decodes one BC6H unsigned block written in mode 11 to half-float bit patterns (RGB). The
/// cook writes no other mode; another is refused.
pub fn bc6h_decode_block(block: &[u8; 16]) -> Result<[[u16; 3]; 16], AssetError> {
    let mut bits = BitReader {
        value: u128::from_le_bytes(*block),
        at: 0,
    };
    let mode = bits.get(5);
    if mode != 0b00011 {
        return Err(AssetError::Texture(format!(
            "BC6H mode bits {mode:05b}: only mode 11 (00011) is decoded here"
        )));
    }
    let a: [u32; 3] = std::array::from_fn(|_| bits.get(10));
    let b: [u32; 3] = std::array::from_fn(|_| bits.get(10));
    let palette = bc6h_palette(a, b);
    Ok(std::array::from_fn(|i| {
        palette[bits.get(if i == 0 { 3 } else { 4 }) as usize]
    }))
}

// --- BC4 (and BC5 = two BC4 blocks) ---

fn bc4_palette(r0: u8, r1: u8) -> [u8; 8] {
    let (a, b) = (u32::from(r0), u32::from(r1));
    let mut p = [r0, r1, 0, 0, 0, 0, 0, 0];
    if r0 > r1 {
        for (k, slot) in p.iter_mut().enumerate().skip(2) {
            let k = k as u32;
            *slot = (((8 - k) * a + (k - 1) * b + 3) / 7) as u8;
        }
    } else {
        for (k, slot) in p.iter_mut().enumerate().take(6).skip(2) {
            let k = k as u32;
            *slot = (((6 - k) * a + (k - 1) * b + 2) / 5) as u8;
        }
        p[6] = 0;
        p[7] = 255;
    }
    p
}

/// Encodes 16 single-channel values as a BC4 block.
pub fn bc4_encode_block(values: &[u8; 16]) -> [u8; 8] {
    let max = *values.iter().max().expect("16");
    let min = *values.iter().min().expect("16");
    let palette = bc4_palette(max, min);
    let mut bits = 0u64;
    for (i, v) in values.iter().enumerate() {
        let k = palette
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| (i32::from(**p) - i32::from(*v)).abs())
            .map(|(k, _)| k)
            .expect("8");
        bits |= (k as u64) << (3 * i);
    }
    let mut out = [0u8; 8];
    out[0] = max;
    out[1] = min;
    out[2..].copy_from_slice(&bits.to_le_bytes()[..6]);
    out
}

pub fn bc4_decode_block(block: &[u8; 8]) -> [u8; 16] {
    let palette = bc4_palette(block[0], block[1]);
    let mut raw = [0u8; 8];
    raw[..6].copy_from_slice(&block[2..]);
    let bits = u64::from_le_bytes(raw);
    std::array::from_fn(|i| palette[((bits >> (3 * i)) & 7) as usize])
}

/// Peak signal-to-noise ratio in decibels between two equal-length byte images.
pub fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let mse = a
        .iter()
        .zip(b)
        .map(|(x, y)| {
            let d = f64::from(*x) - f64::from(*y);
            d * d
        })
        .sum::<f64>()
        / a.len().max(1) as f64;
    if mse == 0.0 {
        f64::INFINITY
    } else {
        10.0 * (255.0f64 * 255.0 / mse).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_image(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
                out.extend([
                    (fx * 255.0) as u8,
                    (fy * 255.0) as u8,
                    (((fx * 9.0).sin() * 0.5 + 0.5) * 255.0) as u8,
                    (((fy * 5.0).cos() * 0.5 + 0.5) * 255.0) as u8,
                ]);
            }
        }
        out
    }

    /// Mostly one colour direction per block, like most real textures, plus a little noise.
    fn smooth_image(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut seed = 7u32;
        for y in 0..h {
            for x in 0..w {
                let t = 0.5 + 0.5 * (x as f32 * 0.11 + y as f32 * 0.07).sin();
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let noise = ((seed >> 16) % 5) as f32 - 2.0;
                let lerp = |a: f32, b: f32| (a + (b - a) * t + noise).clamp(0.0, 255.0) as u8;
                out.extend([
                    lerp(30.0, 220.0),
                    lerp(60.0, 180.0),
                    lerp(200.0, 40.0),
                    lerp(255.0, 128.0),
                ]);
            }
        }
        out
    }

    fn bc7_round_trip(rgba: &[u8], w: u32, h: u32) -> (CookedTexture, Vec<u8>, f64, i32) {
        let texture = TextureIr {
            name: "t".into(),
            width: w,
            height: h,
            pixels: Pixels::Rgba8(rgba.to_vec()),
            srgb: false,
        };
        let cooked =
            cook_texture(&texture, TextureUsage::Linear, Compression::Block, true).unwrap();
        let back = cooked.level_rgba8(0).unwrap();
        let max = rgba
            .iter()
            .zip(&back)
            .map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs())
            .max()
            .unwrap();
        let db = psnr(rgba, &back);
        (cooked, back, db, max)
    }

    #[test]
    fn bc7_meets_its_error_bound() {
        let (w, h) = (64, 48);
        let (cooked, _, db, max) = bc7_round_trip(&smooth_image(w, h), w, h);
        assert_eq!(cooked.format, TextureFormat::Bc7);
        assert_eq!(cooked.mips.len(), 7);
        assert!(db > 42.0, "BC7 PSNR {db:.1} dB on smooth content");
        assert!(max <= 8, "max error {max}");
        // Four channels varying independently in two directions is the worst case for
        // mode 6 alone; partitioned modes are still to do.
        let (_, _, db, max) = bc7_round_trip(&test_image(w, h), w, h);
        assert!(db > 30.0, "BC7 PSNR {db:.1} dB on independent channels");
        assert!(max <= 32, "max error {max} on independent channels");
        let texture = TextureIr {
            name: "t".into(),
            width: w,
            height: h,
            pixels: Pixels::Rgba8(smooth_image(w, h)),
            srgb: false,
        };
        // Flat blocks are within one step (mode 6 shares a parity bit across channels), and
        // exact when every channel has the same parity.
        let flat = [[10u8, 200, 30, 255]; 16];
        for (a, b) in bc7_decode_block(&bc7_encode_block(&flat))
            .unwrap()
            .iter()
            .zip(&flat)
        {
            for c in 0..4 {
                assert!((i32::from(a[c]) - i32::from(b[c])).abs() <= 1);
            }
        }
        let even = [[10u8, 200, 30, 254]; 16];
        assert_eq!(bc7_decode_block(&bc7_encode_block(&even)).unwrap(), even);
        // Re-encoding is deterministic.
        assert_eq!(
            cook_texture(&texture, TextureUsage::Linear, Compression::Block, true).unwrap(),
            cooked
        );
        let mut other_mode = [0u8; 16];
        other_mode[0] = 1;
        assert!(bc7_decode_block(&other_mode).is_err());
    }

    #[test]
    fn bc5_normals_meet_their_error_bound() {
        let (w, h) = (32u32, 32u32);
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let nx = (x as f32 / w as f32 - 0.5) * 1.2;
                let ny = (y as f32 / h as f32 - 0.5) * 1.2;
                let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
                rgba.extend([nx, ny, nz].map(|v| ((v * 0.5 + 0.5) * 255.0).round() as u8));
                rgba.push(255);
            }
        }
        let texture = TextureIr {
            name: "n".into(),
            width: w,
            height: h,
            pixels: Pixels::Rgba8(rgba.clone()),
            srgb: false,
        };
        let cooked =
            cook_texture(&texture, TextureUsage::Normal, Compression::Block, false).unwrap();
        assert_eq!(cooked.format, TextureFormat::Bc5);
        let back = cooked.level_rgba8(0).unwrap();
        for (a, b) in rgba.as_chunks::<4>().0.iter().zip(back.as_chunks::<4>().0) {
            for c in 0..2 {
                assert!(
                    (i32::from(a[c]) - i32::from(b[c])).abs() <= 2,
                    "{a:?} {b:?}"
                );
            }
        }
        // BC4 error is at most a fourteenth of the block's range, plus rounding.
        let values: [u8; 16] = std::array::from_fn(|i| (i * 13 + 7) as u8);
        let decoded = bc4_decode_block(&bc4_encode_block(&values));
        for (a, b) in values.iter().zip(decoded) {
            assert!((i32::from(*a) - i32::from(b)).abs() <= (195 - 7) / 14 + 1);
        }
    }

    #[test]
    fn uncompressed_srgb_hdr_and_mtex_round_trip() {
        let rgba = test_image(5, 3);
        let texture = TextureIr {
            name: "c".into(),
            width: 5,
            height: 3,
            pixels: Pixels::Rgba8(rgba.clone()),
            srgb: true,
        };
        let cooked = cook_texture(
            &texture,
            TextureUsage::Color,
            Compression::Uncompressed,
            true,
        )
        .unwrap();
        assert_eq!(cooked.format, TextureFormat::Rgba8Srgb);
        assert_eq!(cooked.level_rgba8(0).unwrap(), rgba, "level 0 is lossless");
        assert_eq!(
            cooked.mips.iter().map(|m| m.len()).collect::<Vec<_>>(),
            [5 * 3 * 4, 2 * 4, 4]
        );
        let bytes = cooked.encode();
        assert_eq!(CookedTexture::decode(&bytes).unwrap(), cooked);
        for cut in [0, 7, bytes.len() - 1] {
            assert!(CookedTexture::decode(&bytes[..cut]).is_err());
        }
        let hdr = TextureIr {
            name: "h".into(),
            width: 2,
            height: 2,
            pixels: Pixels::RgbaF32([4.0, 0.5, 0.25, 1.0].repeat(4)),
            srgb: false,
        };
        let cooked =
            cook_texture(&hdr, TextureUsage::Color, Compression::Uncompressed, true).unwrap();
        assert_eq!(cooked.format, TextureFormat::Rgba16F);
        assert_eq!(
            f16_to_f32(u16::from_le_bytes([cooked.mips[0][0], cooked.mips[0][1]])),
            4.0
        );
        let cooked = cook_texture(&hdr, TextureUsage::Color, Compression::Block, true).unwrap();
        assert_eq!(cooked.format, TextureFormat::Bc6h);
        assert_eq!(CookedTexture::decode(&cooked.encode()).unwrap(), cooked);
    }

    /// HDR gradients from a hundredth to a few thousand, in three colour directions and with a
    /// little noise, the way skies, probes and emissive maps vary.
    fn hdr_gradients(w: u32, h: u32) -> Vec<f32> {
        let mut out = Vec::new();
        let mut seed = 11u32;
        for y in 0..h {
            for x in 0..w {
                let t = x as f32 / (w - 1) as f32;
                let band = (y * 3 / h) as usize;
                let level = 0.01 * 2f32.powf(t * 18.0);
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let noise = 1.0 + ((seed >> 16) % 64) as f32 / 1600.0;
                let tint = [[1.0, 0.8, 0.6], [0.3, 0.5, 1.0], [1.0, 1.0, 1.0]][band];
                out.extend(tint.map(|c| c * level * noise));
                out.push(1.0);
            }
        }
        out
    }

    /// Log2 error between a source value and its decode, with a floor so near-black values do
    /// not dominate.
    fn log_error(source: f32, decoded: f32) -> f32 {
        let floor = 1.0 / 1024.0;
        ((decoded.max(0.0) + floor).log2() - (source.max(0.0) + floor).log2()).abs()
    }

    fn cook_hdr(texels: Vec<f32>, w: u32, h: u32, mips: bool) -> CookedTexture {
        let texture = TextureIr {
            name: "hdr".into(),
            width: w,
            height: h,
            pixels: Pixels::RgbaF32(texels),
            srgb: false,
        };
        cook_texture(&texture, TextureUsage::Linear, Compression::Block, mips).unwrap()
    }

    #[test]
    fn bc6h_round_trip_error_bound() {
        let (w, h) = (64, 48);
        let source = hdr_gradients(w, h);
        let cooked = cook_hdr(source.clone(), w, h, true);
        assert_eq!(cooked.format, TextureFormat::Bc6h);
        assert_eq!(cooked.mips.len(), 7);
        assert_eq!(
            cooked.mips[0].len() * 8,
            (w * h * 8) as usize,
            "an eighth of RGBA16F"
        );
        let back: Vec<f32> = cooked
            .level_rgba16f(0)
            .unwrap()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| f16_to_f32(u16::from_le_bytes(*c)))
            .collect();
        let errors: Vec<f32> = source
            .as_chunks::<4>()
            .0
            .iter()
            .zip(back.as_chunks::<4>().0)
            .flat_map(|(s, d)| (0..3).map(move |c| log_error(s[c], d[c])))
            .collect();
        let mean = errors.iter().sum::<f32>() / errors.len() as f32;
        let worst = errors.iter().copied().fold(0.0, f32::max);
        // Measured here: a mean of 0.018 and a worst of 0.09 stops (log2). These gradients climb
        // 1.1 stops across a block, and 16 palette steps over that are 0.07 stops apart, so
        // the bound is BC6H's 4-bit index precision, not the fit.
        assert!(mean < 0.025, "mean log2 error {mean}");
        assert!(worst < 0.12, "worst log2 error {worst}");
        // Channels that vary independently in two directions are the worst case for one line a
        // block; mode 11 is the only mode written yet.
        let crossed: Vec<f32> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                let level = 0.02 * 2f32.powf(x * 0.2);
                [
                    level,
                    level * (0.3 + y * 0.01),
                    40.0 / (1.0 + y * 0.25),
                    1.0,
                ]
            })
            .collect();
        let back: Vec<f32> = cook_hdr(crossed.clone(), w, h, false)
            .level_rgba16f(0)
            .unwrap()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| f16_to_f32(u16::from_le_bytes(*c)))
            .collect();
        let errors: Vec<f32> = crossed
            .as_chunks::<4>()
            .0
            .iter()
            .zip(back.as_chunks::<4>().0)
            .flat_map(|(s, d)| (0..3).map(move |c| log_error(s[c], d[c])))
            .collect();
        let crossed_mean = errors.iter().sum::<f32>() / errors.len() as f32;
        let crossed_worst = errors.iter().copied().fold(0.0, f32::max);
        // Measured here: a mean of 0.042 and a worst of 0.51 stops. Partitioned modes, which
        // fit two lines a block, are still to do.
        assert!(
            crossed_mean < 0.06,
            "mean log2 error {crossed_mean} on crossed channels"
        );
        assert!(
            crossed_worst < 0.6,
            "worst log2 error {crossed_worst} on crossed channels"
        );
        // BC6H has no alpha; it decodes as 1.
        assert!(back.as_chunks::<4>().0.iter().all(|p| p[3] == 1.0));
        // Same texels, same bytes.
        assert_eq!(cook_hdr(source, w, h, true), cooked);
    }

    #[test]
    fn bc6h_blocks_decode_as_written() {
        // A flat block is exact to the half-float step at mode 11's precision.
        for value in [0.0f32, 0.02, 1.0, 37.5, 60000.0] {
            let block = bc6h_encode_block(&[[value; 3]; 16]);
            assert_eq!(block[0] & 0x1f, 0b00011, "mode 11");
            for texel in bc6h_decode_block(&block).unwrap() {
                for half in texel {
                    let got = f16_to_f32(half);
                    assert!(log_error(value, got) < 0.01, "{value} decoded as {got}");
                }
            }
        }
        // Hand-built: endpoints 0 and 1023 decode to 0 and the largest finite half, and the
        // indices pick between them.
        let mut bits = BitWriter::default();
        bits.put(0b00011, 5);
        for c in [0, 0, 0, 1023, 1023, 1023] {
            bits.put(c, 10);
        }
        bits.put(0, 3);
        for _ in 1..16 {
            bits.put(15, 4);
        }
        let texels = bc6h_decode_block(&bits.value.to_le_bytes()).unwrap();
        assert_eq!(texels[0], [0; 3]);
        assert_eq!(texels[1], [0x7bff; 3]);
        // Negative, NaN and overflowing inputs encode as 0 and the largest half.
        let odd = bc6h_decode_block(&bc6h_encode_block(&[[-1.0, f32::NAN, 1e9]; 16])).unwrap();
        assert_eq!(odd[0], [0, 0, 0x7bff]);
        // Other modes are refused.
        let mut other = [0u8; 16];
        other[0] = 0b00010;
        assert!(bc6h_decode_block(&other).is_err());
    }

    #[test]
    fn hdr_sources_bc6h_cannot_hold_stay_rgba16f() {
        let opaque = [4.0, 0.5, 0.25, 1.0].repeat(16);
        let cases = [
            // Alpha that is not 1, as in an EXR with a mask.
            (
                opaque
                    .iter()
                    .enumerate()
                    .map(|(i, v)| if i == 7 { 0.5 } else { *v })
                    .collect(),
                TextureUsage::Linear,
            ),
            // A negative component.
            (
                opaque
                    .iter()
                    .enumerate()
                    .map(|(i, v)| if i == 4 { -0.25 } else { *v })
                    .collect(),
                TextureUsage::Color,
            ),
            // A float normal map keeps its precision.
            (opaque.clone(), TextureUsage::Normal),
        ];
        for (texels, usage) in cases {
            let texture = TextureIr {
                name: "hdr".into(),
                width: 4,
                height: 4,
                pixels: Pixels::RgbaF32(texels.clone()),
                srgb: false,
            };
            let cooked = cook_texture(&texture, usage, Compression::Block, false).unwrap();
            assert_eq!(cooked.format, TextureFormat::Rgba16F, "{usage:?}");
            let back: Vec<f32> = cooked.mips[0]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| f16_to_f32(u16::from_le_bytes(*c)))
                .collect();
            assert_eq!(back, texels, "these values are exact in half floats");
        }
        // NaN and infinity do not count as negative: BC6H takes them (as 0 and the largest half).
        let odd = [f32::NAN, f32::INFINITY, 1.0, 1.0].repeat(16);
        assert_eq!(cook_hdr(odd, 4, 4, false).format, TextureFormat::Bc6h);
    }

    /// The golden's 8x8 input, built from half-float bit patterns stepped by integers so it is
    /// the same on every platform: an eighth of a stop a texel across, three channel tints, and
    /// a little noise from the low bits.
    fn golden_hdr() -> Vec<f32> {
        let mut out = Vec::new();
        let mut seed = 11u32;
        for y in 0..8u16 {
            for x in 0..8u16 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let noise = ((seed >> 16) % 16) as u16;
                let base = 0x2400 + x * 0x80 + y * 0x300 + noise;
                let tint = [[0, 0x100, 0x200], [0x200, 0x100, 0], [0, 0, 0]][usize::from(y % 3)];
                out.extend(tint.map(|t| f16_to_f32(base - t)));
                out.push(1.0);
            }
        }
        out
    }

    /// The cooked bytes of a fixed 8x8 HDR image. A change here changes every HDR cook.
    #[test]
    fn bc6h_format_golden() {
        let cooked = cook_hdr(golden_hdr(), 8, 8, true);
        assert_eq!(cooked.format, TextureFormat::Bc6h);
        let bytes = cooked.encode();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden/bc6h_gradients.mtex");
        // `EUC_BLESS=1` writes the golden after a deliberate format change; a person reviews it.
        if std::env::var_os("EUC_BLESS").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
        }
        let golden = std::fs::read(&path).expect("tests/golden/bc6h_gradients.mtex");
        assert_eq!(
            bytes, golden,
            "BC6H cook bytes changed; bump TEXTURE_PROCESSOR_VERSION"
        );
    }
}
