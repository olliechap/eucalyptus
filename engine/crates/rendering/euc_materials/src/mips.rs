//! Mip chains for material textures, made on the CPU when a texture is uploaded: a 2 × 2 box
//! filter in linear light for sRGB colour, renormalised for normal maps, and optionally with
//! alpha scaled per level so an alpha-tested texture keeps the share of texels it covers at its
//! cutoff (leaves and fences do not thin out with distance).

/// How [`crate::MaterialRuntime::upload_texture_with`] makes a texture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureOptions {
    /// A full mip chain (the default). Off for UI or pixel-art textures sampled at their own
    /// size.
    pub mips: bool,
    /// A tangent-space normal map in RGB: each level's normals are averaged as vectors and
    /// renormalised. Its data must not be sRGB.
    pub normal_map: bool,
    /// For alpha-tested textures, the material's cutoff: each level's alpha is scaled so the
    /// share of texels at or over the cutoff matches level 0's.
    pub alpha_cutoff: Option<f32>,
}

impl Default for TextureOptions {
    fn default() -> Self {
        Self {
            mips: true,
            normal_map: false,
            alpha_cutoff: None,
        }
    }
}

impl TextureOptions {
    /// One level, no chain: UI and pixel-art textures.
    pub fn no_mips() -> Self {
        Self {
            mips: false,
            ..Self::default()
        }
    }

    /// A normal map with a renormalised chain.
    pub fn normal_map() -> Self {
        Self {
            normal_map: true,
            ..Self::default()
        }
    }

    /// An alpha-tested texture whose chain keeps its coverage at `cutoff`.
    pub fn masked(cutoff: f32) -> Self {
        Self {
            alpha_cutoff: Some(cutoff),
            ..Self::default()
        }
    }
}

/// Levels in a full chain for a `width` × `height` texture, down to 1 × 1.
pub fn mip_count(width: u32, height: u32) -> u32 {
    32 - width.max(height).max(1).leading_zeros()
}

fn srgb_to_linear(v: u8) -> f32 {
    let c = f32::from(v) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5) as u8
}

/// A level as linear floats, four a texel.
struct Level {
    width: u32,
    height: u32,
    texels: Vec<[f32; 4]>,
}

fn decode(rgba8: &[u8], width: u32, height: u32, srgb: bool, normal: bool) -> Level {
    let table: Vec<f32> = (0..=255u8).map(srgb_to_linear).collect();
    let texels = rgba8
        .as_chunks::<4>()
        .0
        .iter()
        .map(|t| {
            let channel = |i: usize| {
                if normal {
                    f32::from(t[i]) / 255.0 * 2.0 - 1.0
                } else if srgb {
                    table[t[i] as usize]
                } else {
                    f32::from(t[i]) / 255.0
                }
            };
            [channel(0), channel(1), channel(2), f32::from(t[3]) / 255.0]
        })
        .collect();
    Level {
        width,
        height,
        texels,
    }
}

fn encode(level: &Level, srgb: bool, normal: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(level.texels.len() * 4);
    for t in &level.texels {
        for c in &t[..3] {
            out.push(if normal {
                ((c * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u8
            } else if srgb {
                linear_to_srgb(*c)
            } else {
                (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
            });
        }
        out.push((t[3].clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
    }
    out
}

/// The next level: each texel the mean of the 2 × 2 (or, on an odd edge, clamped) block below.
fn halve(level: &Level, normal: bool) -> Level {
    let (w, h) = ((level.width / 2).max(1), (level.height / 2).max(1));
    let mut texels = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.0f32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let sx = (x * 2 + dx).min(level.width - 1);
                let sy = (y * 2 + dy).min(level.height - 1);
                let t = level.texels[(sy * level.width + sx) as usize];
                for i in 0..4 {
                    sum[i] += t[i] * 0.25;
                }
            }
            if normal {
                let len = (sum[0] * sum[0] + sum[1] * sum[1] + sum[2] * sum[2]).sqrt();
                if len > 1e-6 {
                    for c in &mut sum[..3] {
                        *c /= len;
                    }
                } else {
                    sum[..3].copy_from_slice(&[0.0, 0.0, 1.0]);
                }
            }
            texels.push(sum);
        }
    }
    Level {
        width: w,
        height: h,
        texels,
    }
}

/// Share of `level`'s texels whose alpha times `scale` reaches `cutoff`.
fn coverage(level: &Level, cutoff: f32, scale: f32) -> f32 {
    let n = level
        .texels
        .iter()
        .filter(|t| t[3] * scale >= cutoff)
        .count();
    n as f32 / level.texels.len().max(1) as f32
}

/// Scales `level`'s alpha so its coverage at `cutoff` is `want` (as near as a bisection gets).
fn keep_coverage(level: &mut Level, cutoff: f32, want: f32) {
    let (mut lo, mut hi) = (0.0f32, 4.0f32);
    for _ in 0..16 {
        let mid = (lo + hi) * 0.5;
        if coverage(level, cutoff, mid) < want {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    for t in &mut level.texels {
        t[3] = (t[3] * hi).min(1.0);
    }
}

/// Every level of `rgba8` (a `width` × `height` RGBA8 image) from level 0 down to 1 × 1, as
/// RGBA8, or level 0 alone when `options.mips` is off.
pub fn mip_chain(
    rgba8: &[u8],
    width: u32,
    height: u32,
    srgb: bool,
    options: TextureOptions,
) -> Vec<Vec<u8>> {
    let mut levels = vec![rgba8.to_vec()];
    if !options.mips || mip_count(width, height) == 1 {
        return levels;
    }
    let normal = options.normal_map;
    let srgb = srgb && !normal;
    let base = decode(rgba8, width, height, srgb, normal);
    let cutoff = options
        .alpha_cutoff
        .filter(|c| c.is_finite() && *c > 0.0 && *c < 1.0);
    let want = cutoff.map(|c| coverage(&base, c, 1.0));
    // Each level is made from the unscaled level above, so a coverage scale never compounds.
    let mut level = base;
    while level.width > 1 || level.height > 1 {
        level = halve(&level, normal);
        match (cutoff, want) {
            (Some(c), Some(w)) => {
                let mut scaled = Level {
                    width: level.width,
                    height: level.height,
                    texels: level.texels.clone(),
                };
                keep_coverage(&mut scaled, c, w);
                levels.push(encode(&scaled, srgb, normal));
            }
            _ => levels.push(encode(&level, srgb, normal)),
        }
    }
    levels
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(size: u32, cell: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for y in 0..size {
            for x in 0..size {
                let on = (x / cell + y / cell).is_multiple_of(2);
                let v = if on { 255 } else { 0 };
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
        out
    }

    #[test]
    fn a_256_checkerboard_has_nine_levels_down_to_one_texel() {
        let levels = mip_chain(&checker(256, 1), 256, 256, false, TextureOptions::default());
        assert_eq!(levels.len(), 9);
        assert_eq!(mip_count(256, 256), 9);
        for (i, level) in levels.iter().enumerate() {
            let side = 256usize >> i;
            assert_eq!(level.len(), side * side * 4);
        }
        // A one-texel checker averages to mid grey in linear data.
        assert_eq!(levels[1][0], 128);
        // Without mips, one level.
        let one = mip_chain(&checker(256, 1), 256, 256, false, TextureOptions::no_mips());
        assert_eq!(one.len(), 1);
        // Odd and oblong sizes reach 1 x 1.
        let odd = mip_chain(&[9u8; 5 * 3 * 4], 5, 3, false, TextureOptions::default());
        assert_eq!(odd.len(), 3);
        assert_eq!(odd[2].len(), 4);
    }

    #[test]
    fn srgb_levels_average_in_linear_light() {
        let levels = mip_chain(&checker(4, 1), 4, 4, true, TextureOptions::default());
        // Half white, half black in light is sRGB 188, not 128.
        assert!(
            (i32::from(levels[1][0]) - 188).abs() <= 1,
            "{}",
            levels[1][0]
        );
    }

    #[test]
    fn normal_map_levels_stay_unit_length() {
        // Normals tilted +X and -X in alternate texels average to straight up.
        let mut rgba = Vec::new();
        for i in 0..16 {
            let x = if i % 2 == 0 { 0.6f32 } else { -0.6 };
            let z = (1.0 - x * x).sqrt();
            let e = |v: f32| ((v * 0.5 + 0.5) * 255.0 + 0.5) as u8;
            rgba.extend_from_slice(&[e(x), e(0.0), e(z), 255]);
        }
        let levels = mip_chain(&rgba, 4, 4, false, TextureOptions::normal_map());
        let t = &levels[1][..4];
        let d = |v: u8| f32::from(v) / 255.0 * 2.0 - 1.0;
        let (x, y, z) = (d(t[0]), d(t[1]), d(t[2]));
        assert!(x.abs() < 0.02 && y.abs() < 0.02 && z > 0.98, "{t:?}");
    }

    #[test]
    fn masked_chains_keep_their_coverage() {
        // Thin leaves: one texel in four opaque.
        let mut rgba = Vec::new();
        for y in 0..64u32 {
            for x in 0..64u32 {
                let a = if x % 2 == 0 && y % 2 == 0 { 255 } else { 0 };
                rgba.extend_from_slice(&[40, 120, 30, a]);
            }
        }
        let cover = |level: &[u8]| {
            let n = level
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|t| t[3] >= 128)
                .count();
            n as f32 / (level.len() / 4) as f32
        };
        let plain = mip_chain(&rgba, 64, 64, true, TextureOptions::default());
        // Averaged, every texel of level 1 is a quarter alpha: the leaves vanish.
        assert_eq!(cover(&plain[1]), 0.0);
        let kept = mip_chain(&rgba, 64, 64, true, TextureOptions::masked(0.5));
        for level in &kept[..4] {
            assert!(cover(level) >= 0.24, "coverage {}", cover(level));
        }
    }
}
