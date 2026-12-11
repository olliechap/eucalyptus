//! Texture cooking: mip chains, BC7 (every mode, `crate::bc7`) for colour and linear data, BC5 for normal
//! maps, BC6H (unsigned: mode 11 and the two-region modes) for HDR sources and an uncompressed fallback. The cooked
//! `MTEX` format and the block decoders live in `euc_asset_format` (APIPE-21), which the
//! encoders share their palettes with; they are re-exported here.

use euc_asset_format::bc::{
    bc4_palette, bc6h_interpolate, bc6h_pack_block, bc6h_palette, bc6h_region, bc6h_unquantize,
    bc6h_unquantize_bits, bc7_palette, Bc6hMode, BC6H_ANCHORS, BC6H_MODES, BC6H_WEIGHTS3,
    BC7_WEIGHTS4,
};
pub use euc_asset_format::{
    bc4_decode_block, bc6h_decode_block, bc7_decode_block, CookedTexture, TextureFormat,
};
use euc_asset_format::{f32_to_f16, rgb9e5_encode};

use std::sync::Arc;

use euc_kernel::JobSystem;

use crate::bc7::{bc7_encode_block_with, Bc7Quality};
use crate::etc2::{eac11_encode_block, eac_encode_block, etc2_rgb_encode_block};
use crate::ir::{Pixels, TextureIr, TextureUsage};
use crate::raster::{srgb_decode, srgb_encode};
use crate::AssetError;

/// The texture processor's version. Bump it on any change to cooked texture bytes.
///
/// 5: BC7 in every mode, chosen per block (APIPE-14).
/// 6: BC6H nudges every two-region mode near the best, not only the best (APIPE-40).
/// 7: the sRGB stage reads checked-in tables, not the platform's `powf` (APIPE-51).
pub const TEXTURE_PROCESSOR_VERSION: u32 = 7;

/// Whether a cook target wants block compression.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Compression {
    /// RGBA8 (or RGBA16F for HDR): fast to cook, for the editor.
    #[default]
    Uncompressed,
    /// BC7 for colour and linear data, BC5 for normal maps, BC6H for HDR.
    Block,
    /// For adapters without BC (APIPE-50, reviews/apipe50-encoder-ruling.md): ETC2 RGB8 for
    /// opaque colour and linear data, ETC2 RGBA8 (EAC alpha) where the alpha is not all 255,
    /// EAC RG11 for normal maps and RGB9E5 for HDR. A new value, not a family inside `Block`,
    /// so every other target's fingerprint, which prints this, keeps its key.
    Etc2,
}

/// Encoder choices a cook makes beyond the target's compression (APIPE-14).
#[derive(Clone, Default)]
pub struct TextureCookOptions {
    /// `cook.bc7_quality`: how hard the BC7 encoder searches.
    pub bc7: Bc7Quality,
    /// A pool to spread level preparation and a level's blocks over; `None` does both on the
    /// calling thread. Each texel and each block is made on its own into its own slot, so the
    /// bytes are the same either way and on any number of workers (APIPE-14, APIPE-52).
    pub jobs: Option<Arc<JobSystem>>,
}

impl std::fmt::Debug for TextureCookOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextureCookOptions")
            .field("bc7", &self.bc7)
            .field("jobs", &self.jobs.as_ref().map(|j| j.worker_count()))
            .finish()
    }
}

/// Blocks a pool job encodes at once: enough to outweigh a job's cost, few enough to spread
/// a 512 x 512 level over sixteen workers. Tests split small images too.
#[cfg(not(test))]
const BLOCKS_PER_JOB: usize = 1024;
#[cfg(test)]
const BLOCKS_PER_JOB: usize = 8;

/// Texels a pool job prepares at once in level preparation (APIPE-52): linearising the
/// source, filtering a mip and storing a level. Tests split small images too.
#[cfg(not(test))]
const TEXELS_PER_JOB: usize = 16 * 1024;
#[cfg(test)]
const TEXELS_PER_JOB: usize = 64;

/// `count` values, value `i` from `make(i)`, made `per_job` at a time on `jobs` when there is
/// one. Each result goes to its own index and depends on `i` alone, so the bytes are the same
/// on the calling thread and on any number of workers.
fn par_map<T: Copy + Default + Send>(
    count: usize,
    per_job: usize,
    jobs: Option<&JobSystem>,
    make: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    par_fill(T::default(), count, per_job, jobs, make)
}

/// [`par_map`] over a buffer first filled with `zero`: an all-zero value lets the allocator
/// hand over zeroed pages instead of writing every slot on the calling thread (the review of
/// #1030, C3), so the serial part of a level stays an allocation.
fn par_fill<T: Copy + Send>(
    zero: T,
    count: usize,
    per_job: usize,
    jobs: Option<&JobSystem>,
    make: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    let mut out = vec![zero; count];
    match jobs {
        Some(jobs) if count > per_job => {
            jobs.parallel_chunks_mut(&mut out, per_job, |offset, part| {
                for (k, value) in part.iter_mut().enumerate() {
                    *value = make(offset + k);
                }
            });
        }
        _ => {
            for (i, value) in out.iter_mut().enumerate() {
                *value = make(i);
            }
        }
    }
    out
}

/// Whether `test` holds for every index below `count`, checked `TEXELS_PER_JOB` at a time on
/// `jobs` when there is one.
fn par_all(count: usize, jobs: Option<&JobSystem>, test: impl Fn(usize) -> bool + Sync) -> bool {
    let parts = count.div_ceil(TEXELS_PER_JOB);
    par_map(parts, 1, jobs, |part| {
        let start = part * TEXELS_PER_JOB;
        (start..(start + TEXELS_PER_JOB).min(count)).all(&test)
    })
    .into_iter()
    .all(|held| held)
}

/// Encodes `count` 16-byte blocks, block `i` from `encode(i)`, on `jobs` when there is one.
/// Each result goes to its own index, so the order the jobs run in never shows.
fn encode_blocks<const N: usize>(
    count: usize,
    jobs: Option<&JobSystem>,
    encode: impl Fn(usize) -> [u8; N] + Sync,
) -> Vec<u8> {
    par_fill([0u8; N], count, BLOCKS_PER_JOB, jobs, encode).into_flattened()
}

/// [`cook_texture_with`] with the default options.
pub fn cook_texture(
    texture: &TextureIr,
    usage: TextureUsage,
    compression: Compression,
    mips: bool,
) -> Result<CookedTexture, AssetError> {
    cook_texture_with(
        texture,
        usage,
        compression,
        mips,
        &TextureCookOptions::default(),
    )
}

/// Builds mips and encodes every level for `usage` and `compression`. HDR sources cook to
/// RGBA16F uncompressed and BC6H in block cooks. BC6H has no alpha and no negative values, so
/// an HDR source that uses either, or a float normal map, stays RGBA16F in a block cook too.
/// A data image keeps its authored bytes: one level of linear RGBA8 whatever the target asks.
pub fn cook_texture_with(
    texture: &TextureIr,
    usage: TextureUsage,
    compression: Compression,
    mips: bool,
    options: &TextureCookOptions,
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
    let jobs = options.jobs.as_deref();
    // Filter in linear float. Level preparation runs on the pool too (APIPE-52), one texel to
    // a slot, so its bytes do not depend on the worker count.
    let texels = texture.width as usize * texture.height as usize;
    let mut level: Vec<[f32; 4]> = match &texture.pixels {
        Pixels::Rgba8(p) => {
            let p = p.as_chunks::<4>().0;
            par_map(texels, TEXELS_PER_JOB, jobs, |i| {
                let c = p[i];
                let lin = |v: u8| {
                    if usage == TextureUsage::Color {
                        srgb_decode(v)
                    } else {
                        f32::from(v) / 255.0
                    }
                };
                [lin(c[0]), lin(c[1]), lin(c[2]), f32::from(c[3]) / 255.0]
            })
        }
        Pixels::RgbaF32(p) => {
            let p = p.as_chunks::<4>().0;
            par_map(texels, TEXELS_PER_JOB, jobs, |i| p[i])
        }
    };
    let bc6h_safe = usage != TextureUsage::Normal
        && par_all(level.len(), jobs, |i| {
            let p = level[i];
            p[3] == 1.0 && p[..3].iter().all(|c| !c.is_finite() || *c >= 0.0)
        });
    // ETC2 RGB8 has no alpha: a texture whose alpha is not all 255 once stored takes RGBA8.
    let opaque = par_all(level.len(), jobs, |i| {
        (level[i][3].clamp(0.0, 1.0) * 255.0).round() == 255.0
    });
    let format = match (hdr, usage, compression) {
        (true, _, Compression::Block) if bc6h_safe => TextureFormat::Bc6h,
        (true, _, Compression::Etc2) if bc6h_safe => TextureFormat::Rgb9e5,
        (true, _, _) => TextureFormat::Rgba16F,
        (_, TextureUsage::Color, Compression::Uncompressed) => TextureFormat::Rgba8Srgb,
        (_, TextureUsage::Color, Compression::Block) => TextureFormat::Bc7Srgb,
        (_, TextureUsage::Linear, Compression::Uncompressed) => TextureFormat::Rgba8,
        (_, TextureUsage::Linear, Compression::Block) => TextureFormat::Bc7,
        (_, TextureUsage::Normal, Compression::Uncompressed) => TextureFormat::Rgba8,
        (_, TextureUsage::Normal, Compression::Block) => TextureFormat::Bc5,
        (_, TextureUsage::Color, Compression::Etc2) if opaque => TextureFormat::Etc2Rgb8Srgb,
        (_, TextureUsage::Color, Compression::Etc2) => TextureFormat::Etc2Rgba8Srgb,
        (_, TextureUsage::Linear, Compression::Etc2) if opaque => TextureFormat::Etc2Rgb8,
        (_, TextureUsage::Linear, Compression::Etc2) => TextureFormat::Etc2Rgba8,
        (_, TextureUsage::Normal, Compression::Etc2) => TextureFormat::EacRg11,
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
            options,
        ));
        if !mips || (w == 1 && h == 1) {
            break;
        }
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        level = downsample(&level, w, h, nw, nh, usage == TextureUsage::Normal, jobs);
        (w, h) = (nw, nh);
    }
    Ok(out)
}

/// The next mip of `src`: each texel the box filter of its 2 x 2 parent texels, edges
/// clamped, a normal map's renormalised. Texels are made on `jobs` when there is one.
fn downsample(
    src: &[[f32; 4]],
    w: u32,
    h: u32,
    nw: u32,
    nh: u32,
    normal: bool,
    jobs: Option<&JobSystem>,
) -> Vec<[f32; 4]> {
    let (w, h) = (w as usize, h as usize);
    let nw = nw as usize;
    par_map(nw * nh as usize, TEXELS_PER_JOB, jobs, |i| {
        let (x, y) = (i % nw, i / nw);
        {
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
            sum
        }
    })
}

fn encode_level(
    level: &[[f32; 4]],
    w: u32,
    h: u32,
    format: TextureFormat,
    srgb: bool,
    options: &TextureCookOptions,
) -> Vec<u8> {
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
    let jobs = options.jobs.as_deref();
    let rgba8 = || par_map(level.len(), TEXELS_PER_JOB, jobs, |i| to8(&level[i]));
    match format {
        TextureFormat::Rgba16F => par_map(level.len(), TEXELS_PER_JOB, jobs, |i| {
            let p = level[i];
            let mut out = [0u8; 8];
            for (c, v) in p.iter().enumerate() {
                out[c * 2..c * 2 + 2].copy_from_slice(&f32_to_f16(*v).to_le_bytes());
            }
            out
        })
        .into_flattened(),
        TextureFormat::Rgba8 | TextureFormat::Rgba8Srgb => rgba8().into_flattened(),
        TextureFormat::Rgb9e5 => par_map(level.len(), TEXELS_PER_JOB, jobs, |i| {
            let p = level[i];
            rgb9e5_encode([p[0], p[1], p[2]]).to_le_bytes()
        })
        .into_flattened(),
        TextureFormat::Etc2Rgb8
        | TextureFormat::Etc2Rgb8Srgb
        | TextureFormat::Etc2Rgba8
        | TextureFormat::Etc2Rgba8Srgb => {
            let rgba8 = rgba8();
            let alpha = matches!(
                format,
                TextureFormat::Etc2Rgba8 | TextureFormat::Etc2Rgba8Srgb
            );
            let texels = block_texels(&rgba8, w, h);
            if alpha {
                encode_blocks(texels.count, jobs, |b| {
                    let t = texels.get(b);
                    let mut out = [0u8; 16];
                    out[..8].copy_from_slice(&eac_encode_block(&t.map(|t| t[3])));
                    out[8..].copy_from_slice(&etc2_rgb_encode_block(&t));
                    out
                })
            } else {
                encode_blocks(texels.count, jobs, |b| {
                    etc2_rgb_encode_block(&texels.get(b))
                })
            }
        }
        TextureFormat::EacRg11 => {
            // Eleven bits from the float level, not eight: finer than BC5's endpoints.
            let to11 = |v: f32| round_half_away(v.clamp(0.0, 1.0) * 2047.0) as u16;
            let rg = par_map(level.len(), TEXELS_PER_JOB, jobs, |i| {
                [to11(level[i][0]), to11(level[i][1])]
            });
            let texels = block_texels(&rg, w, h);
            encode_blocks(texels.count, jobs, |b| {
                let t = texels.get(b);
                let mut out = [0u8; 16];
                out[..8].copy_from_slice(&eac11_encode_block(&t.map(|t| t[0])));
                out[8..].copy_from_slice(&eac11_encode_block(&t.map(|t| t[1])));
                out
            })
        }
        TextureFormat::Bc6h => {
            let (w, h) = (w as usize, h as usize);
            let across = w.div_ceil(4);
            encode_blocks(across * h.div_ceil(4), jobs, |b| {
                let (bx, by) = (b % across, b / across);
                let texels: [[f32; 3]; 16] = std::array::from_fn(|i| {
                    let x = (bx * 4 + i % 4).min(w - 1);
                    let y = (by * 4 + i / 4).min(h - 1);
                    let p = level[y * w + x];
                    [p[0], p[1], p[2]]
                });
                bc6h_encode_block(&texels)
            })
        }
        TextureFormat::Bc7 | TextureFormat::Bc7Srgb | TextureFormat::Bc5 => {
            let rgba8 = rgba8();
            let (w, h) = (w as usize, h as usize);
            let across = w.div_ceil(4);
            encode_blocks(across * h.div_ceil(4), jobs, |b| {
                let (bx, by) = (b % across, b / across);
                let texels: [[u8; 4]; 16] = std::array::from_fn(|i| {
                    let x = (bx * 4 + i % 4).min(w - 1);
                    let y = (by * 4 + i / 4).min(h - 1);
                    rgba8[y * w + x]
                });
                if format == TextureFormat::Bc5 {
                    let mut out = [0u8; 16];
                    out[..8].copy_from_slice(&bc4_encode_block(&texels.map(|t| t[0])));
                    out[8..].copy_from_slice(&bc4_encode_block(&texels.map(|t| t[1])));
                    out
                } else {
                    bc7_encode_block_with(&texels, options.bc7)
                }
            })
        }
    }
}

/// A level's 4 x 4 blocks, edges clamped as the BC encoders clamp them.
struct BlockTexels<'a, T> {
    level: &'a [T],
    w: usize,
    h: usize,
    across: usize,
    count: usize,
}

fn block_texels<T: Copy>(level: &[T], w: u32, h: u32) -> BlockTexels<'_, T> {
    let (w, h) = (w as usize, h as usize);
    let across = w.div_ceil(4);
    BlockTexels {
        level,
        w,
        h,
        across,
        count: across * h.div_ceil(4),
    }
}

impl<T: Copy> BlockTexels<'_, T> {
    /// Block `b`'s texels, row-major.
    fn get(&self, b: usize) -> [T; 16] {
        let (bx, by) = (b % self.across, b / self.across);
        std::array::from_fn(|i| {
            let x = (bx * 4 + i % 4).min(self.w - 1);
            let y = (by * 4 + i / 4).min(self.h - 1);
            self.level[y * self.w + x]
        })
    }
}

// --- BC7 mode 6 ---

struct Bc7Fit {
    error: u32,
    q: [[u8; 4]; 2],
    p: [u8; 2],
    indices: [u8; 16],
}

/// `f32::round` (half away from zero) for every value the encoders round, without the
/// library call baseline x86-64 makes for it: exact for every finite value below 2^31 in
/// magnitude, where the truncation and the fraction are exact (`round_matches_the_library`);
/// the sign of a zero result may differ, which no caller sees (each clamps it to 0 first).
pub(crate) fn round_half_away(v: f32) -> f32 {
    let whole = v as i32 as f32;
    let fraction = v - whole;
    if fraction >= 0.5 {
        whole + 1.0
    } else if fraction <= -0.5 {
        whole - 1.0
    } else {
        whole
    }
}

/// Quantises float endpoints with each p-bit pair and picks the best indices: each texel the
/// palette entry with the least squared error, the lowest index on ties.
fn bc7_fit(texels: &[[u8; 4]; 16], e0: [f32; 4], e1: [f32; 4]) -> Bc7Fit {
    let texels: [[i32; 4]; 16] = texels.map(|t| t.map(i32::from));
    let mut best = Bc7Fit {
        error: u32::MAX,
        q: [[0; 4]; 2],
        p: [0; 2],
        indices: [0; 16],
    };
    for p0 in 0..2u8 {
        for p1 in 0..2u8 {
            let quant = |e: [f32; 4], p: u8| -> [u8; 4] {
                e.map(|v| round_half_away((v - f32::from(p)) / 2.0).clamp(0.0, 127.0) as u8)
            };
            let (q0, q1) = (quant(e0, p0), quant(e1, p1));
            let a = q0.map(|v| (v << 1) | p0);
            let b = q1.map(|v| (v << 1) | p1);
            let palette = bc7_palette(a, b);
            // Channel by channel across the entries, so the 16 errors of a texel compute
            // side by side.
            let entries: [[i32; 16]; 4] =
                std::array::from_fn(|c| std::array::from_fn(|k| i32::from(palette[k][c])));
            let mut error = 0;
            let mut indices = [0u8; 16];
            for (i, t) in texels.iter().enumerate() {
                let mut errors = [0i32; 16];
                for (c, row) in entries.iter().enumerate() {
                    for (e, q) in errors.iter_mut().zip(row) {
                        let d = t[c] - q;
                        *e += d * d;
                    }
                }
                // The least error and, among equals, the lowest entry: the least of
                // `error * 16 + entry` (errors are below 2^19, so it fits).
                let mut key = [0i32; 16];
                for (k, (key, e)) in key.iter_mut().zip(&errors).enumerate() {
                    *key = e << 4 | k as i32;
                }
                let pick = key.into_iter().min().expect("16 entries");
                indices[i] = (pick & 15) as u8;
                error += (pick >> 4) as u32;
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

/// Encodes one 4x4 block (row-major RGBA8) as BC7 mode 6: [`Bc7Quality::Fast`], the encoder
/// before APIPE-14, byte for byte. The lightmap bake and the impostor step call it under their
/// own step versions; the texture cook calls [`bc7_encode_block_with`].
pub fn bc7_encode_block(texels: &[[u8; 4]; 16]) -> [u8; 16] {
    let px: [[f32; 4]; 16] = texels.map(|t| t.map(f32::from));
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

/// The nearest 10-bit endpoint to `t` in the interpolation range.
fn bc6h_quantize(t: f32) -> u32 {
    let guess = ((t - 32.0) / 64.0).round().clamp(0.0, 1023.0) as u32;
    (guess.saturating_sub(1)..=(guess + 1).min(1023))
        .min_by_key(|q| (bc6h_unquantize(*q) as f32 - t).abs().to_bits())
        .unwrap_or(guess)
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

/// Encodes one 4x4 block of linear RGB (row-major) as BC6H unsigned: mode 11 (one colour line)
/// or, where it fits the block with less error, one of the ten two-region modes (LGT-33). The
/// same texels always give the same bytes, on any machine.
pub fn bc6h_encode_block(texels: &[[f32; 3]; 16]) -> [u8; 16] {
    bc6h_encode_block_within(texels, BC6H_NUDGE_WITHIN)
}

/// `bc6h_encode_block` with run-time captures' nudge policy: only the best two-region block is
/// nudged (`BC6H_RUNTIME_NUDGE_WITHIN`, 1/1), not every mode within 5/4 of it: LGT-34's encoder,
/// byte for byte. The oracle `euc_lighting`'s shipping GPU encoder
/// (`lighting.capture_encode_two_region`) is held to; the cook never calls it. A block can
/// differ from the cook's, never with less error.
#[doc(hidden)]
pub fn bc6h_encode_block_runtime(texels: &[[f32; 3]; 16]) -> [u8; 16] {
    bc6h_encode_block_within(texels, BC6H_RUNTIME_NUDGE_WITHIN)
}

/// `bc6h_encode_block` with the two-region search nudging the modes within `nudge_within` of
/// the best (at 1/1 the best block alone).
fn bc6h_encode_block_within(texels: &[[f32; 3]; 16], nudge_within: (u64, u64)) -> [u8; 16] {
    let halves: [[u16; 3]; 16] = texels.map(|t| t.map(bc6h_half));
    let (block, error) = bc6h_mode11(&halves);
    match bc6h_two_region(&halves, error, nudge_within) {
        Some(two) if two.error < error => two.pack(),
        _ => block,
    }
}

/// Encodes one 4x4 block as BC6H unsigned mode 11 only: APIPE-06's encoder, which LGT-32's GPU
/// encoder follows bit for bit.
pub fn bc6h_encode_block_mode11(texels: &[[f32; 3]; 16]) -> [u8; 16] {
    bc6h_mode11(&texels.map(|t| t.map(bc6h_half))).0
}

/// The mode 11 block for `halves` and its error.
fn bc6h_mode11(halves: &[[u16; 3]; 16]) -> ([u8; 16], u64) {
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
        let (fit, error) = bc6h_indices(halves, qa, qb);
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
        let (fit, error) = bc6h_indices(halves, qa, qb);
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
                    let (fit, error) = bc6h_indices(halves, ta, tb);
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
    (bits.value.to_le_bytes(), best)
}

// --- BC6H unsigned, two-region modes (LGT-33) ---
//
// Modes 1 to 10 split the block into two regions by one of 32 partitions and give each its
// own colour line, with 3-bit indices. They differ in how their 75 endpoint bits are spent:
// the first endpoint (w) at 6 to 11 bits and the other three as signed deltas from it at 4 to
// 6 bits per channel, or (mode 10) all four at 6 bits. The search: every partition is scored by
// a line through each region without quantisation; the best few, when they promise less error
// than mode 11's block, are fitted in every mode (quantised, refitted by least squares, the
// first endpoint pairs oriented for the anchors), and every mode whose best block comes within
// a ratio of the best mode's error has its endpoints nudged (APIPE-40): a mode a step coarser
// can win on the sum of squares before nudging and lose after, as at a half-float exponent step.
// The ratio is a policy: the cook nudges within 5/4 (`BC6H_NUDGE_WITHIN`); run-time captures'
// GPU encoder nudges the best block alone (`BC6H_RUNTIME_NUDGE_WITHIN`, 1/1: LGT-34's choice and
// cost), which `bc6h_encode_block_runtime` follows.

/// How many partitions, best first by the estimate, are fitted in every mode.
const BC6H_PARTITIONS_FITTED: usize = 2;

/// How many rounds of endpoint nudges each nudged two-region block gets.
const BC6H_NUDGE_ROUNDS: usize = 2;

/// Which modes the cook nudges: those whose error after the refits is within this ratio
/// (numerator, denominator) of the best mode's (APIPE-40).
const BC6H_NUDGE_WITHIN: (u64, u64) = (5, 4);

/// Which modes run-time captures' encoder nudges: at 1/1 the best block alone, the first of
/// equal errors in partition-then-mode order, as LGT-34's encoder chose it, at LGT-34's cost
/// (APIPE-40 review C6).
const BC6H_RUNTIME_NUDGE_WITHIN: (u64, u64) = (1, 1);

/// A two-region block: the mode (index into `BC6H_MODES`), the partition, the four endpoints
/// at the mode's base precision (absolute, not deltas), the indices and the error.
#[derive(Clone, Copy)]
struct TwoRegion {
    mode: usize,
    partition: u32,
    ends: [[u32; 3]; 4],
    indices: [u8; 16],
    error: u64,
}

impl TwoRegion {
    fn pack(&self) -> [u8; 16] {
        let m = &BC6H_MODES[self.mode];
        let fields: [[u32; 3]; 4] = std::array::from_fn(|e| {
            std::array::from_fn(|c| {
                if e == 0 || !m.transformed {
                    self.ends[e][c]
                } else {
                    let delta = self.ends[e][c] as i32 - self.ends[0][c] as i32;
                    delta as u32 & ((1 << m.delta_bits[c]) - 1)
                }
            })
        });
        bc6h_pack_block(self.mode, &fields, self.partition, &self.indices)
    }
}

/// The nearest `bits`-bit endpoint to `t` in the interpolation range.
fn bc6h_quantize_bits(t: f32, bits: u32) -> u32 {
    let max = (1u32 << bits) - 1;
    let scale = (1u32 << bits) as f32 / 65536.0;
    let guess = (t * scale - 0.5).round().clamp(0.0, max as f32) as u32;
    (guess.saturating_sub(1)..=(guess + 1).min(max))
        .min_by_key(|q| (bc6h_unquantize_bits(*q, bits) as f32 - t).abs().to_bits())
        .unwrap_or(guess)
}

/// Whether endpoints (absolute, at the base precision) can be stored in `m`: in the
/// transformed modes x, y and z must lie within a signed delta of w.
fn bc6h_fits(m: &Bc6hMode, ends: &[[u32; 3]; 4]) -> bool {
    !m.transformed
        || ends[1..].iter().all(|e| {
            (0..3).all(|c| {
                let half = 1i32 << (m.delta_bits[c] - 1);
                (-half..half).contains(&(e[c] as i32 - ends[0][c] as i32))
            })
        })
}

/// Indices and error for two-region endpoints, with each region's endpoints swapped where its
/// anchor would need an index's top bit. `None` when the swapped endpoints do not fit the mode.
fn bc6h_two_region_fit(
    halves: &[[u16; 3]; 16],
    mode: usize,
    partition: u32,
    mut ends: [[u32; 3]; 4],
) -> Option<TwoRegion> {
    let m = &BC6H_MODES[mode];
    let unq = ends.map(|e| e.map(|v| bc6h_unquantize_bits(v, m.base_bits)));
    let palettes: [[[u16; 3]; 8]; 2] = std::array::from_fn(|r| {
        std::array::from_fn(|k| bc6h_interpolate(unq[2 * r], unq[2 * r + 1], BC6H_WEIGHTS3[k]))
    });
    let mut indices = [0u8; 16];
    let mut error = 0;
    for (i, texel) in halves.iter().enumerate() {
        let palette = &palettes[bc6h_region(partition, i)];
        let (k, e) = palette
            .iter()
            .enumerate()
            .map(|(k, p)| (k, bc6h_error(texel, p)))
            .min_by_key(|(_, e)| *e)
            .expect("8 entries");
        indices[i] = k as u8;
        error += e;
    }
    let anchors = [0, usize::from(BC6H_ANCHORS[partition as usize])];
    for (r, anchor) in anchors.into_iter().enumerate() {
        if indices[anchor] >= 4 {
            ends.swap(2 * r, 2 * r + 1);
            for (i, k) in indices.iter_mut().enumerate() {
                if bc6h_region(partition, i) == r {
                    *k = 7 - *k;
                }
            }
        }
    }
    bc6h_fits(m, &ends).then_some(TwoRegion {
        mode,
        partition,
        ends,
        indices,
        error,
    })
}

/// A line through one region's points (in the interpolation range), from the region's sums:
/// its mean, principal axis and extent along it, and an estimate of the error 3-bit indices
/// between its ends would leave, unquantised, in squared half steps: the points' squared
/// distance off the line plus a uniform spread over the 7 steps between the ends.
#[derive(Clone, Copy)]
struct RegionLine {
    mean: [f32; 3],
    axis: [f32; 3],
    lo: f32,
    hi: f32,
    estimate: f32,
}

impl RegionLine {
    /// `sums` holds the region's count, sum of points and the six sums of their products
    /// (xx, xy, xz, yy, yz, zz); `members` iterates the region's points.
    fn fit<'a>(sums: &[f32; 10], members: impl Iterator<Item = &'a [f32; 3]> + Clone) -> Self {
        let n = sums[0];
        let mean = [sums[1] / n, sums[2] / n, sums[3] / n];
        let m = |a: usize, b: usize, k: usize| sums[k] - n * mean[a] * mean[b];
        let cov = [
            [m(0, 0, 4), m(0, 1, 5), m(0, 2, 6)],
            [m(0, 1, 5), m(1, 1, 7), m(1, 2, 8)],
            [m(0, 2, 6), m(1, 2, 8), m(2, 2, 9)],
        ];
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
        let (lo, hi) = members.clone().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
            (lo.min(along(p)), hi.max(along(p)))
        });
        let off: f32 = members
            .map(|p| {
                let s = along(p);
                (0..3)
                    .map(|c| {
                        let d = p[c] - mean[c] - axis[c] * s;
                        d * d
                    })
                    .sum::<f32>()
            })
            .sum();
        let step = (hi - lo) / 7.0;
        let scale = (31.0f32 / 64.0) * (31.0 / 64.0);
        RegionLine {
            mean,
            axis,
            lo,
            hi,
            estimate: (off + n * step * step / 12.0) * scale,
        }
    }

    /// The line's ends, the one nearer `anchor` first (its index must be in the lower half).
    fn ends(&self, anchor: &[f32; 3]) -> [[f32; 3]; 2] {
        let at = |s: f32| -> [f32; 3] {
            std::array::from_fn(|c| (self.mean[c] + self.axis[c] * s).clamp(0.0, 65535.0))
        };
        let ends = [at(self.lo), at(self.hi)];
        let distance = |e: &[f32; 3]| {
            (0..3)
                .map(|c| (anchor[c] - e[c]) * (anchor[c] - e[c]))
                .sum::<f32>()
        };
        if distance(&ends[1]) < distance(&ends[0]) {
            [ends[1], ends[0]]
        } else {
            ends
        }
    }
}

/// Quantises four endpoints (in the interpolation range) for mode `m`, keeping x, y and z
/// within a delta of w where the mode stores deltas.
fn bc6h_quantize_ends(m: &Bc6hMode, ends: &[[f32; 3]; 4]) -> [[u32; 3]; 4] {
    let mut q = ends.map(|e| e.map(|v| bc6h_quantize_bits(v, m.base_bits)));
    if m.transformed {
        let max = (1i32 << m.base_bits) - 1;
        let w = q[0];
        for e in q.iter_mut().skip(1) {
            for c in 0..3 {
                let half = 1i32 << (m.delta_bits[c] - 1);
                let lo = (w[c] as i32 - half).max(0);
                let hi = (w[c] as i32 + half - 1).min(max);
                e[c] = (e[c] as i32).clamp(lo, hi) as u32;
            }
        }
    }
    q
}

/// Least-squares endpoints for each region given its indices, in the interpolation range; a
/// region whose indices are all equal keeps `ends`.
fn bc6h_two_region_refit(
    points: &[[f32; 3]; 16],
    fit: &TwoRegion,
    ends: [[f32; 3]; 4],
) -> [[f32; 3]; 4] {
    let mut out = ends;
    for r in 0..2 {
        let (mut aa, mut ab, mut bb) = (0.0f32, 0.0f32, 0.0f32);
        let (mut ax, mut bx) = ([0.0f32; 3], [0.0f32; 3]);
        for (i, p) in points.iter().enumerate() {
            if bc6h_region(fit.partition, i) != r {
                continue;
            }
            let v = BC6H_WEIGHTS3[usize::from(fit.indices[i])] as f32 / 64.0;
            let u = 1.0 - v;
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
            continue;
        }
        out[2 * r] = std::array::from_fn(|c| ((ax[c] * bb - bx[c] * ab) / det).clamp(0.0, 65535.0));
        out[2 * r + 1] =
            std::array::from_fn(|c| ((bx[c] * aa - ax[c] * ab) / det).clamp(0.0, 65535.0));
    }
    out
}

/// The best two-region block for `halves`, nudging every mode within `nudge_within` of the best
/// mode's error (at 1/1 the best block alone, ties to the first), or `None` when no partition's estimate beats mode 11's error `mode11` (or
/// nothing fits).
fn bc6h_two_region(
    halves: &[[u16; 3]; 16],
    mode11: u64,
    nudge_within: (u64, u64),
) -> Option<TwoRegion> {
    bc6h_two_region_ranked(halves, mode11, nudge_within).map(|(two, _)| two)
}

/// How the two-region search chose a block (APIPE-40): how many modes it nudged, and the rank
/// of the winner among them by its error before the nudges (0: the best before nudging).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bc6hNudges {
    /// The modes whose endpoints were nudged: those within the policy's ratio of the best.
    pub nudged: usize,
    /// The winner's place among the nudged modes, best before nudging first.
    pub winner_rank: usize,
}

/// `bc6h_encode_block`'s block for `texels` and, when it is a two-region block, how the search
/// chose it (the cook's policy, 5/4). A diagnostic for the GPU encoder's parity tests (APIPE-40), which need blocks where
/// more than one mode is nudged and a mode other than the first wins; the cook never calls it.
#[doc(hidden)]
pub fn bc6h_encode_block_nudges(texels: &[[f32; 3]; 16]) -> ([u8; 16], Option<Bc6hNudges>) {
    let halves: [[u16; 3]; 16] = texels.map(|t| t.map(bc6h_half));
    let (block, error) = bc6h_mode11(&halves);
    match bc6h_two_region_ranked(&halves, error, BC6H_NUDGE_WITHIN) {
        Some((two, nudges)) if two.error < error => (two.pack(), Some(nudges)),
        _ => (block, None),
    }
}

/// `bc6h_round_trip_error_bound`'s crossed channels, `w` by `h`, row-major RGB: red and green
/// climb along x (green's share along y) and blue falls along y, so the channels vary in two
/// directions, the one-line worst case APIPE-40 fixed. Shared with `euc_lighting`'s GPU parity
/// test, which holds the GPU encoder to `bc6h_encode_block` (5/4) and `bc6h_encode_block_runtime`
/// (1/1) on it.
#[doc(hidden)]
pub fn bc6h_crossed_channels(w: u32, h: u32) -> Vec<[f32; 3]> {
    (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            let level = 0.02 * 2f32.powf(x * 0.2);
            [level, level * (0.3 + y * 0.01), 40.0 / (1.0 + y * 0.25)]
        })
        .collect()
}

/// `bc6h_two_region` with how it chose its block.
fn bc6h_two_region_ranked(
    halves: &[[u16; 3]; 16],
    mode11: u64,
    nudge_within: (u64, u64),
) -> Option<(TwoRegion, Bc6hNudges)> {
    let points: [[f32; 3]; 16] = halves.map(|h| h.map(|v| f32::from(v) * 64.0 / 31.0));
    let products: [[f32; 10]; 16] = points.map(|p| {
        [
            1.0,
            p[0],
            p[1],
            p[2],
            p[0] * p[0],
            p[0] * p[1],
            p[0] * p[2],
            p[1] * p[1],
            p[1] * p[2],
            p[2] * p[2],
        ]
    });
    let mut lines: Vec<(u32, [RegionLine; 2], f32)> = (0..32u32)
        .map(|p| {
            let regions: [RegionLine; 2] = std::array::from_fn(|r| {
                let mut sums = [0.0f32; 10];
                for (i, q) in products.iter().enumerate() {
                    if bc6h_region(p, i) == r {
                        for (s, v) in sums.iter_mut().zip(q) {
                            *s += v;
                        }
                    }
                }
                let members = points
                    .iter()
                    .enumerate()
                    .filter(move |(i, _)| bc6h_region(p, *i) == r)
                    .map(|(_, q)| q);
                RegionLine::fit(&sums, members)
            });
            let estimate = regions[0].estimate + regions[1].estimate;
            (p, regions, estimate)
        })
        .collect();
    // Best first; equal estimates keep the lower partition (a stable sort).
    lines.sort_by(|a, b| a.2.total_cmp(&b.2));
    if lines[0].2 >= mode11 as f32 {
        return None;
    }
    // The best fit in each mode, over the partitions fitted, with the partition's rank by the
    // estimate.
    let mut per_mode: [Option<(usize, TwoRegion)>; 10] = [None; 10];
    for (rank, (partition, regions, _)) in lines.iter().take(BC6H_PARTITIONS_FITTED).enumerate() {
        let anchor = usize::from(BC6H_ANCHORS[*partition as usize]);
        let [a, b] = regions[0].ends(&points[0]);
        let [c, d] = regions[1].ends(&points[anchor]);
        let ends = &[a, b, c, d];
        for (mode, m) in BC6H_MODES.iter().enumerate().take(10) {
            let mut fit =
                bc6h_two_region_fit(halves, mode, *partition, bc6h_quantize_ends(m, ends));
            // Two least-squares refits from the chosen indices, while they lower the error.
            let mut current = *ends;
            for _ in 0..2 {
                let Some(f) = fit else { break };
                current = bc6h_two_region_refit(&points, &f, current);
                let next =
                    bc6h_two_region_fit(halves, mode, *partition, bc6h_quantize_ends(m, &current));
                match next {
                    Some(n) if n.error < f.error => fit = Some(n),
                    _ => break,
                }
            }
            if let Some(fit) = fit
                && per_mode[mode].is_none_or(|(_, b)| fit.error < b.error)
            {
                per_mode[mode] = Some((rank, fit));
            }
        }
    }
    let mut ranked: Vec<(usize, TwoRegion)> = per_mode.into_iter().flatten().collect();
    let nudged = if nudge_within.0 == nudge_within.1 {
        // 1/1: the best block alone, chosen as LGT-34 chose it, the first of equal errors in
        // partition-then-mode order. Not its ties too: the modes with 11-bit endpoints give the
        // same block wherever their deltas fit, so on smooth capture content ties are common,
        // and nudging each costs run-time captures about 1.4x LGT-34's encode (review C6).
        ranked.sort_by_key(|(rank, f)| (f.error, *rank, f.mode));
        1
    } else {
        // Best first; equal errors keep the lower mode (a stable sort).
        ranked.sort_by_key(|(_, f)| f.error);
        let limit = ranked.first()?.1.error.saturating_mul(nudge_within.0) / nudge_within.1;
        ranked.iter().take_while(|(_, f)| f.error <= limit).count()
    };
    let fits = ranked.into_iter().map(|(_, f)| f);
    let (winner_rank, two) = fits
        .into_iter()
        .take(nudged)
        .map(|f| bc6h_two_region_nudge(halves, f))
        .enumerate()
        // Equal errors keep the block that was better before its nudges.
        .reduce(|best, f| if f.1.error < best.1.error { f } else { best })?;
    Some((
        two,
        Bc6hNudges {
            nudged,
            winner_rank,
        },
    ))
}

/// Nudges each endpoint channel of `best` a step or two, at its mode's precision, while that
/// lowers the error.
fn bc6h_two_region_nudge(halves: &[[u16; 3]; 16], mut best: TwoRegion) -> TwoRegion {
    let m = &BC6H_MODES[best.mode];
    let max = (1i32 << m.base_bits) - 1;
    for _ in 0..BC6H_NUDGE_ROUNDS {
        let mut improved = false;
        for e in 0..4 {
            for c in 0..3 {
                for delta in [-2i32, -1, 1, 2] {
                    let moved = best.ends[e][c] as i32 + delta;
                    if !(0..=max).contains(&moved) {
                        continue;
                    }
                    let mut ends = best.ends;
                    ends[e][c] = moved as u32;
                    if let Some(fit) = bc6h_two_region_fit(halves, best.mode, best.partition, ends)
                        && fit.error < best.error
                    {
                        best = fit;
                        improved = true;
                    }
                }
            }
        }
        if !improved {
            break;
        }
    }
    best
}

// --- BC4 (and BC5 = two BC4 blocks) ---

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
    use euc_asset_format::f16_to_f32;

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

    /// APIPE-50: the `Etc2` compression picks its format by usage and alpha, and each format
    /// reads back near its source (measured here; the bounds sit just under the measure).
    #[test]
    fn etc2_cooks_each_usage_to_its_format_within_its_bound() {
        let (w, h) = (64, 48);
        let cook = |rgba: Vec<u8>, usage| {
            let texture = TextureIr {
                name: "t".into(),
                width: w,
                height: h,
                pixels: Pixels::Rgba8(rgba),
                srgb: usage == TextureUsage::Color,
            };
            cook_texture(&texture, usage, Compression::Etc2, true).unwrap()
        };
        let opaque = |mut rgba: Vec<u8>| {
            rgba.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
            rgba
        };
        let rgb_psnr = |a: &[u8], b: &[u8]| {
            let rgb = |v: &[u8]| -> Vec<u8> { v.chunks(4).flat_map(|p| p[..3].to_vec()).collect() };
            psnr(&rgb(a), &rgb(b))
        };
        let alpha_psnr = |a: &[u8], b: &[u8]| {
            let alpha = |v: &[u8]| -> Vec<u8> { v.chunks(4).map(|p| p[3]).collect() };
            psnr(&alpha(a), &alpha(b))
        };
        let mut measured = Vec::new();
        for (name, image) in [
            ("smooth", smooth_image(w, h)),
            ("independent", test_image(w, h)),
        ] {
            for usage in [TextureUsage::Linear, TextureUsage::Color] {
                let srgb = usage == TextureUsage::Color;
                let cooked = cook(opaque(image.clone()), usage);
                let want = if srgb {
                    TextureFormat::Etc2Rgb8Srgb
                } else {
                    TextureFormat::Etc2Rgb8
                };
                assert_eq!(cooked.format, want);
                assert_eq!(cooked.mips.len(), 7);
                assert_eq!(cooked.mips[0].len(), 16 * 12 * 8);
                let back = cooked.level_rgba8(0).unwrap();
                measured.push((name, usage, rgb_psnr(&opaque(image.clone()), &back), None));
                let cooked = cook(image.clone(), usage);
                let want = if srgb {
                    TextureFormat::Etc2Rgba8Srgb
                } else {
                    TextureFormat::Etc2Rgba8
                };
                assert_eq!(cooked.format, want);
                assert_eq!(cooked.mips[0].len(), 16 * 12 * 16);
                let back = cooked.level_rgba8(0).unwrap();
                measured.push((
                    name,
                    usage,
                    rgb_psnr(&image, &back),
                    Some(alpha_psnr(&image, &back)),
                ));
            }
        }
        eprintln!("ETC2 PSNR (image, usage, rgb dB, alpha dB): {measured:.2?}");
        for (name, usage, rgb, alpha) in &measured {
            // Measured 43.8 and 47.5 dB, alpha 48.7 and 53.5 (APIPE-50).
            let floor = if *name == "smooth" { 43.0 } else { 47.0 };
            assert!(*rgb > floor, "{name} {usage:?}: rgb {rgb:.1} dB");
            if let Some(alpha) = alpha {
                assert!(*alpha > 48.0, "{name} {usage:?}: alpha {alpha:.1} dB");
            }
        }
        // A normal map is EAC RG11: two channels, finer than eight bits.
        let normal = cook(opaque(smooth_image(w, h)), TextureUsage::Normal);
        assert_eq!(normal.format, TextureFormat::EacRg11);
        assert_eq!(normal.mips[0].len(), 16 * 12 * 16);
        let back = normal.level_rgba8(0).unwrap();
        let rg = |v: &[u8]| -> Vec<u8> { v.chunks(4).flat_map(|p| p[..2].to_vec()).collect() };
        let db = psnr(&rg(&smooth_image(w, h)), &rg(&back));
        eprintln!("EAC RG11 PSNR on the normal map's two channels: {db:.2} dB");
        // Measured 47.1 dB.
        assert!(db > 46.5, "RG11 {db:.1} dB");
        // Re-encoding gives the same bytes.
        assert_eq!(
            cook(smooth_image(w, h), TextureUsage::Linear),
            cook(smooth_image(w, h), TextureUsage::Linear)
        );
    }

    /// APIPE-50 C6: an HDR texture that BC6H holds cooks to RGB9E5 under `Etc2`, and one it
    /// cannot hold (alpha, negatives) stays RGBA16F as on every target.
    #[test]
    fn etc2_cooks_hdr_to_rgb9e5() {
        let hdr = |alpha: f32, low: f32| TextureIr {
            name: "hdr".into(),
            width: 8,
            height: 4,
            pixels: Pixels::RgbaF32(
                (0..32)
                    .flat_map(|i| [i as f32 * 0.75, low, 1000.0 / (i + 1) as f32, alpha])
                    .collect(),
            ),
            srgb: false,
        };
        let cooked =
            cook_texture(&hdr(1.0, 0.0), TextureUsage::Color, Compression::Etc2, true).unwrap();
        assert_eq!(cooked.format, TextureFormat::Rgb9e5);
        assert_eq!(cooked.mips.len(), 4);
        assert_eq!(cooked.mips[0].len(), 32 * 4);
        let back = cooked.level_rgba16f(0).unwrap();
        for (i, texel) in back.chunks(8).enumerate() {
            let v = |c: usize| f16_to_f32(u16::from_le_bytes([texel[2 * c], texel[2 * c + 1]]));
            let want = [i as f32 * 0.75, 0.0, 1000.0 / (i + 1) as f32];
            let largest = want.iter().cloned().fold(0.0, f32::max);
            for (c, want) in want.into_iter().enumerate() {
                // Nine mantissa bits of the largest channel's exponent, plus the half store.
                let got = v(c);
                assert!(
                    (got - want).abs() <= largest / 256.0 + want / 1024.0,
                    "{i} {c}: {got} {want}"
                );
            }
            assert_eq!(v(3), 1.0);
        }
        for source in [hdr(0.5, 0.0), hdr(1.0, -1.0)] {
            let cooked =
                cook_texture(&source, TextureUsage::Color, Compression::Etc2, true).unwrap();
            assert_eq!(cooked.format, TextureFormat::Rgba16F);
        }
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
        // mode 6 alone (about 34 dB, worst 32); the other modes hold it better: 41.6 dB,
        // worst 7, measured for APIPE-14.
        let (_, _, db, max) = bc7_round_trip(&test_image(w, h), w, h);
        assert!(db > 41.0, "BC7 PSNR {db:.1} dB on independent channels");
        assert!(max <= 8, "max error {max} on independent channels");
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
        // Every mode decodes (APIPE-14); the reserved mode 8 decodes to zeros.
        let mut other_mode = [0u8; 16];
        other_mode[0] = 1;
        assert!(bc7_decode_block(&other_mode).is_ok());
        assert_eq!(bc7_decode_block(&[0; 16]).unwrap(), [[0; 4]; 16]);
    }

    /// APIPE-14: a level's blocks spread over a pool give the bytes one thread does, for
    /// every block format and BC7 quality, on any worker count; and since APIPE-52 so does
    /// level preparation (linearising, mips, storing), uncompressed and ETC2 too.
    #[test]
    fn blocks_encode_alike_on_any_worker_count() {
        let (w, h) = (42u32, 30u32);
        let ldr = TextureIr {
            name: "t".into(),
            width: w,
            height: h,
            pixels: Pixels::Rgba8(test_image(w, h)),
            srgb: false,
        };
        let hdr = TextureIr {
            name: "hdr".into(),
            width: w,
            height: h,
            pixels: Pixels::RgbaF32(
                (0..w * h)
                    .flat_map(|i| {
                        let (x, y) = ((i % w) as f32, (i / w) as f32);
                        [0.05 * (x + 1.0), 4.0 / (y + 1.0), (x * y) / 64.0, 1.0]
                    })
                    .collect(),
            ),
            srgb: false,
        };
        let pools = [
            None,
            Some(Arc::new(JobSystem::new(1))),
            Some(Arc::new(JobSystem::new(4))),
        ];
        let cases = [
            (
                &ldr,
                TextureUsage::Color,
                Compression::Block,
                Bc7Quality::Fast,
                TextureFormat::Bc7Srgb,
            ),
            (
                &ldr,
                TextureUsage::Linear,
                Compression::Block,
                Bc7Quality::Balanced,
                TextureFormat::Bc7,
            ),
            (
                &ldr,
                TextureUsage::Linear,
                Compression::Block,
                Bc7Quality::Thorough,
                TextureFormat::Bc7,
            ),
            (
                &ldr,
                TextureUsage::Normal,
                Compression::Block,
                Bc7Quality::Balanced,
                TextureFormat::Bc5,
            ),
            (
                &hdr,
                TextureUsage::Linear,
                Compression::Block,
                Bc7Quality::Balanced,
                TextureFormat::Bc6h,
            ),
            (
                &ldr,
                TextureUsage::Color,
                Compression::Uncompressed,
                Bc7Quality::Balanced,
                TextureFormat::Rgba8Srgb,
            ),
            (
                &ldr,
                TextureUsage::Normal,
                Compression::Uncompressed,
                Bc7Quality::Balanced,
                TextureFormat::Rgba8,
            ),
            (
                &hdr,
                TextureUsage::Linear,
                Compression::Uncompressed,
                Bc7Quality::Balanced,
                TextureFormat::Rgba16F,
            ),
            (
                &ldr,
                TextureUsage::Color,
                Compression::Etc2,
                Bc7Quality::Balanced,
                TextureFormat::Etc2Rgba8Srgb,
            ),
            (
                &ldr,
                TextureUsage::Linear,
                Compression::Etc2,
                Bc7Quality::Balanced,
                TextureFormat::Etc2Rgba8,
            ),
            (
                &ldr,
                TextureUsage::Normal,
                Compression::Etc2,
                Bc7Quality::Balanced,
                TextureFormat::EacRg11,
            ),
            (
                &hdr,
                TextureUsage::Linear,
                Compression::Etc2,
                Bc7Quality::Balanced,
                TextureFormat::Rgb9e5,
            ),
        ];
        for (image, usage, compression, bc7, format) in cases {
            let cooks: Vec<CookedTexture> = pools
                .iter()
                .map(|jobs| {
                    let options = TextureCookOptions {
                        bc7,
                        jobs: jobs.clone(),
                    };
                    cook_texture_with(image, usage, compression, true, &options).unwrap()
                })
                .collect();
            assert_eq!(cooks[0].format, format);
            assert!((w * h) as usize > 2 * TEXELS_PER_JOB, "prepared over jobs");
            if compression != Compression::Uncompressed && format != TextureFormat::Rgb9e5 {
                let block = if format == TextureFormat::Etc2Rgb8Srgb {
                    8
                } else {
                    16
                };
                assert!(
                    cooks[0].mips[0].len() / block > 2 * BLOCKS_PER_JOB,
                    "split over jobs"
                );
            }
            assert_eq!(cooks[0], cooks[1], "{format:?} {bc7:?}: one worker");
            assert_eq!(cooks[0], cooks[2], "{format:?} {bc7:?}: four workers");
        }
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
        eprintln!("gradients: mean {mean:.4}, worst {worst:.4} stops");
        // Measured here: a mean of 0.0134 and a worst of 0.0695 stops (log2); mode 11 alone gave
        // 0.018 and 0.09. These gradients climb 1.1 stops across a block, so 4-bit indices on
        // one line are the limit, and the two-region modes' 11-bit endpoints win most blocks.
        assert!(mean < 0.018, "mean log2 error {mean}");
        assert!(worst < 0.09, "worst log2 error {worst}");
        // Channels that vary independently in two directions are the worst case for one line a
        // block, which the two-region modes fit as two.
        let crossed: Vec<f32> = bc6h_crossed_channels(w, h)
            .into_iter()
            .flat_map(|[r, g, b]| [r, g, b, 1.0])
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
        eprintln!("crossed: mean {crossed_mean:.4}, worst {crossed_worst:.4} stops");
        // Measured here: a mean of 0.0278 and a worst of 0.1787 stops (APIPE-40; LGT-33's
        // encoder, which nudged only the best mode, gave a worst of 0.217); mode 11 alone gave
        // 0.042 and 0.51. APIPE-14's target from `intel_tex_2`'s basic profile is a mean of
        // 0.029 and a worst of 0.18. The worst texels are blue across a half-float exponent
        // step (32 to 40 in one region), where a 9-bit endpoint lands just inside 0.18.
        assert!(
            crossed_mean <= 0.029,
            "mean log2 error {crossed_mean} on crossed channels"
        );
        assert!(
            crossed_worst <= 0.18,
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
        // The reserved mode codes are refused.
        let mut other = [0u8; 16];
        other[0] = 0b10011;
        assert!(bc6h_decode_block(&other).is_err());
    }

    /// Squared error, in half steps, of a block's decode against the halves of `texels`.
    fn bc6h_block_error(texels: &[[f32; 3]; 16], block: &[u8; 16]) -> u64 {
        let decoded = bc6h_decode_block(block).unwrap();
        texels
            .iter()
            .zip(&decoded)
            .map(|(t, d)| bc6h_error(&t.map(bc6h_half), d))
            .sum()
    }

    /// Random HDR blocks of several kinds: noise over six decades, two hues within a stop of
    /// each other per channel in two shades each, split by a random partition, and ramps
    /// between two colours.
    fn random_hdr_blocks(count: usize) -> Vec<[[f32; 3]; 16]> {
        let mut seed = 0x2545_f491u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 8) as f32 / 16_777_216.0
        };
        (0..count)
            .map(|n| {
                // Half patterns from 0x1400 (0.001) to 0x6000 (512), a stop being 0x400, so the
                // inputs are the same on every platform.
                let half = |v: f32| f16_to_f32(0x1400 + (v * f32::from(0x4c00u16)) as u16);
                let a_bits: [f32; 3] = std::array::from_fn(|_| next());
                let a = a_bits.map(half);
                let b: [f32; 3] = if n % 3 == 1 {
                    a_bits.map(|v| half((v + (next() * 2.0 - 1.0) / 19.0).clamp(0.0, 1.0)))
                } else {
                    std::array::from_fn(|_| half(next()))
                };
                let split = euc_asset_format::bc::BC6H_PARTITIONS[(next() * 32.0) as usize];
                std::array::from_fn(|i| match n % 3 {
                    0 => std::array::from_fn(|c| a[c] * (0.5 + next())),
                    1 => {
                        let shade = if i / 4 % 2 == 0 { 1.0 } else { 0.8 };
                        let colour = if split >> i & 1 == 1 { b } else { a };
                        colour.map(|v| v * shade)
                    }
                    _ => {
                        std::array::from_fn(|c| a[c] + (b[c] - a[c]) * (i % 4 + i / 4) as f32 / 6.0)
                    }
                })
            })
            .collect()
    }

    /// LGT-33: two shades of a warm colour beside two shades of a cold one (four colours on
    /// no one line, as at a coloured edge in a small mip) keep both hues in a two-region mode,
    /// where one colour line (mode 11) shifts them.
    #[test]
    fn bc6h_two_region_blocks_keep_both_hues() {
        let warm = [[2.0f32, 1.0, 0.5], [1.6, 0.9, 0.5]];
        let cold = [[0.6f32, 0.9, 2.0], [0.6, 1.0, 1.5]];
        // Partition 0: the two left columns and the two right ones.
        let texels: [[f32; 3]; 16] = std::array::from_fn(|i| {
            let shade = i / 4 % 2;
            if i % 4 < 2 {
                warm[shade]
            } else {
                cold[shade]
            }
        });
        let relative = |block: &[u8; 16]| -> f32 {
            let decoded = bc6h_decode_block(block).unwrap();
            texels
                .iter()
                .zip(&decoded)
                .flat_map(|(t, d)| (0..3).map(move |c| (f16_to_f32(d[c]) - t[c]).abs() / t[c]))
                .fold(0.0, f32::max)
        };
        let (block, block11) = (
            bc6h_encode_block(&texels),
            bc6h_encode_block_mode11(&texels),
        );
        assert_ne!(block[0] & 0x1f, 0b00011, "a two-region mode");
        let (e, e11) = (
            bc6h_block_error(&texels, &block),
            bc6h_block_error(&texels, &block11),
        );
        let (two, one) = (relative(&block), relative(&block11));
        eprintln!("two-region: error {e}, worst relative {two}; mode 11: {e11}, {one}");
        // Measured: 34,888 squared half steps and a worst of 4.5% of a channel two-region,
        // 614,696 and 11.6% with mode 11. The regions are 1.7 stops apart in blue, so the
        // deltas only reach them at a two-region mode's 8-bit precision.
        assert!(e * 5 < e11, "{e} against mode 11's {e11}");
        assert!(two < 0.06, "two-region: worst relative error {two}");
        assert!(one > 2.0 * two, "mode 11: worst relative error {one}");
    }

    /// LGT-33: the chosen block is never worse than mode 11's, and two-region modes are chosen
    /// where they help.
    #[test]
    fn bc6h_never_does_worse_than_mode11() {
        let blocks = random_hdr_blocks(600);
        let mut two_region = [0usize; 3];
        let (mut total, mut total11) = (0u64, 0u64);
        for (n, texels) in blocks.iter().enumerate() {
            let (block, block11) = (bc6h_encode_block(texels), bc6h_encode_block_mode11(texels));
            let (e, e11) = (
                bc6h_block_error(texels, &block),
                bc6h_block_error(texels, &block11),
            );
            assert!(e <= e11, "block {n}: {e} against mode 11's {e11}");
            if block != block11 {
                assert!(e < e11, "block {n}: another mode only when it is better");
                two_region[n % 3] += 1;
            }
            total += e;
            total11 += e11;
        }
        eprintln!(
            "two-region blocks by kind {two_region:?}; error {total} against mode 11's {total11}"
        );
        // Most split blocks go two-region, and the error falls by more than half overall.
        assert!(two_region[1] > 150, "{two_region:?}");
        assert!(total * 2 < total11, "{total} against {total11}");
    }

    /// LGT-33: the same texels give the same bytes, and a pinned hash of many blocks holds them
    /// on every machine (the encoder uses only correctly rounded float steps).
    #[test]
    fn bc6h_encode_is_deterministic() {
        let blocks = random_hdr_blocks(300);
        let bytes: Vec<u8> = blocks.iter().flat_map(bc6h_encode_block).collect();
        let again: Vec<u8> = blocks.iter().flat_map(bc6h_encode_block).collect();
        assert_eq!(bytes, again);
        let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
        });
        assert_eq!(
            hash, 0xc0ab347228d967a2,
            "BC6H encoder bytes changed; bump TEXTURE_PROCESSOR_VERSION"
        );
    }

    /// APIPE-40 review C6: run-time captures' policy (`bc6h_encode_block_runtime`, the best block
    /// alone nudged) against the cook's (every mode within 5/4): the cook nudges a superset of
    /// the modes, so its block never has more error, and on the crossed channels it is better in
    /// a few blocks. The run-time policy is LGT-34's encoder byte for byte: its hash is the one
    /// `bc6h_encode_is_deterministic` pinned before APIPE-40. Its bytes move no cooked byte and
    /// no key.
    #[test]
    fn bc6h_runtime_policy_nudges_the_best_only() {
        let blocks = random_hdr_blocks(300);
        let runtime: Vec<[u8; 16]> = blocks.iter().map(bc6h_encode_block_runtime).collect();
        for (texels, r) in blocks.iter().zip(&runtime) {
            let cook = bc6h_encode_block(texels);
            assert!(bc6h_block_error(texels, &cook) <= bc6h_block_error(texels, r));
        }
        let hash = runtime
            .iter()
            .flatten()
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
            });
        assert_eq!(
            hash, 0xcbdfc4687ed65286,
            "the run-time policy is no longer LGT-34's encoder; the GPU capture encoder follows it"
        );
        let (w, h) = (64, 48);
        let crossed = bc6h_crossed_channels(w, h);
        let (mut better, mut equal) = (0, 0);
        for b in 0..(w / 4) * (h / 4) {
            let (bx, by) = (b % (w / 4), b / (w / 4));
            let texels: [[f32; 3]; 16] = std::array::from_fn(|t| {
                crossed[((by * 4 + t as u32 / 4) * w + bx * 4 + t as u32 % 4) as usize]
            });
            let (cook, run) = (
                bc6h_encode_block(&texels),
                bc6h_encode_block_runtime(&texels),
            );
            let (ec, er) = (
                bc6h_block_error(&texels, &cook),
                bc6h_block_error(&texels, &run),
            );
            assert!(ec <= er, "crossed block {b}: cook {ec}, run time {er}");
            if cook == run {
                equal += 1;
            } else {
                better += usize::from(ec < er);
            }
        }
        eprintln!("crossed channels: {equal} blocks the same, {better} better in the cook");
        assert!(better > 0 && equal + better == 192, "{equal} and {better}");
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

    /// APIPE-50 C6: RGB9E5 against the half-float source on BC6H's gradients, in stops.
    #[test]
    fn rgb9e5_round_trip_error_bound() {
        let (w, h) = (64, 48);
        let source = hdr_gradients(w, h);
        let texture = TextureIr {
            name: "hdr".into(),
            width: w,
            height: h,
            pixels: Pixels::RgbaF32(source.clone()),
            srgb: false,
        };
        let cooked = cook_texture(&texture, TextureUsage::Linear, Compression::Etc2, true).unwrap();
        assert_eq!(cooked.format, TextureFormat::Rgb9e5);
        assert_eq!(
            cooked.mips[0].len(),
            (w * h * 4) as usize,
            "half of RGBA16F"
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
        eprintln!("RGB9E5 gradients: mean {mean:.4}, worst {worst:.4} stops");
        assert!(mean < RGB9E5_MEAN_STOPS, "mean log2 error {mean}");
        assert!(worst < RGB9E5_WORST_STOPS, "worst log2 error {worst}");
    }

    /// Bounds just above RGB9E5's measure on `hdr_gradients`: mean 0.0015 and worst 0.0089
    /// stops, against BC6H's 0.0134 and 0.0695 (APIPE-50 C6).
    const RGB9E5_MEAN_STOPS: f32 = 0.002;
    const RGB9E5_WORST_STOPS: f32 = 0.011;

    /// APIPE-50 C2 and C6: the `web-client-etc2` formats' cooked bytes, pinned as files a
    /// person reviews (`EUC_BLESS=1` writes them after a deliberate change).
    #[test]
    fn etc2_format_goldens() {
        let rgba = |w: u32, h: u32, usage| {
            let texture = TextureIr {
                name: "golden".into(),
                width: w,
                height: h,
                pixels: Pixels::Rgba8(smooth_image(w, h)),
                srgb: usage == TextureUsage::Color,
            };
            cook_texture(&texture, usage, Compression::Etc2, true).unwrap()
        };
        let hdr = TextureIr {
            name: "hdr".into(),
            width: 8,
            height: 8,
            pixels: Pixels::RgbaF32(golden_hdr()),
            srgb: false,
        };
        let cases = [
            (
                "etc2_rgba8_srgb.mtex",
                rgba(12, 8, TextureUsage::Color),
                TextureFormat::Etc2Rgba8Srgb,
            ),
            (
                "eac_rg11.mtex",
                rgba(12, 8, TextureUsage::Normal),
                TextureFormat::EacRg11,
            ),
            (
                "rgb9e5_gradients.mtex",
                cook_texture(&hdr, TextureUsage::Linear, Compression::Etc2, true).unwrap(),
                TextureFormat::Rgb9e5,
            ),
        ];
        for (name, cooked, format) in cases {
            assert_eq!(cooked.format, format, "{name}");
            let bytes = cooked.encode();
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/golden")
                .join(name);
            if std::env::var_os("EUC_BLESS").is_some() {
                std::fs::write(&path, &bytes).unwrap();
            }
            let golden = std::fs::read(&path).unwrap_or_else(|_| panic!("tests/golden/{name}"));
            assert_eq!(bytes, golden, "{name}: cook bytes changed");
        }
    }
}
