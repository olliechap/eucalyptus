//! The CPU texture sampler the impostor baker reads materials with (GEOM-05), lifted out so the
//! world cook's HLOD atlas bake (WPART-16) samples materials the same way: an 8-bit texture with
//! a box-filtered mip chain down to one texel, sampled bilinearly with wrapping, in linear
//! values through a checked-in sRGB table. No maths library: the table is built with Newton's
//! method, so the values are the same on every machine.

use crate::impostor::BakeTexture;

// --- sRGB without a maths library ---

/// The fifth root of `x` in (0, 1], by Newton's method from 1: the steps fall to the root and
/// never pass it, and 48 are far more than `f64` needs.
pub fn fifth_root(x: f64) -> f64 {
    let mut y = 1.0f64;
    for _ in 0..48 {
        let y4 = y * y * y * y;
        y = (4.0 * y + x / y4) / 5.0;
    }
    y
}

/// The linear value of each 8-bit sRGB value.
pub fn srgb_table() -> [f32; 256] {
    std::array::from_fn(|i| {
        let s = i as f64 / 255.0;
        let linear = if s <= 0.040_45 {
            s / 12.92
        } else {
            // x^2.4 is x² times the fifth root of x².
            let x = (s + 0.055) / 1.055;
            let x2 = x * x;
            x2 * fifth_root(x2)
        };
        linear as f32
    })
}

/// The 8-bit sRGB value nearest to `linear`.
pub fn srgb_encode(table: &[f32; 256], linear: f32) -> u8 {
    let v = if linear.is_finite() {
        linear.clamp(0.0, 1.0)
    } else {
        0.0
    };
    // The last entry at or below `v`.
    let below = table.partition_point(|entry| *entry <= v).max(1) - 1;
    if below == 255 {
        return 255;
    }
    if v - table[below] > table[below + 1] - v {
        (below + 1) as u8
    } else {
        below as u8
    }
}

pub fn unorm8(v: f32) -> u8 {
    let v = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    };
    (v * 255.0 + 0.5) as u8
}

// --- Textures ---

pub struct TextureLevel {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// A material texture with its mip chain down to one texel.
pub struct Texture<'a> {
    /// The top level.
    pub source: &'a BakeTexture,
    /// The levels below the source's own.
    mips: Vec<TextureLevel>,
}

impl<'a> Texture<'a> {
    pub fn new(source: &'a BakeTexture, table: &[f32; 256]) -> Self {
        let mut mips: Vec<TextureLevel> = Vec::new();
        loop {
            let (last_width, last_height, last_rgba) = match mips.last() {
                Some(l) => (l.width, l.height, &l.rgba[..]),
                None => (source.width, source.height, &source.rgba[..]),
            };
            if last_width <= 1 && last_height <= 1 {
                break;
            }
            let (width, height) = ((last_width / 2).max(1), (last_height / 2).max(1));
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let mut sum = [0.0f32; 4];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(last_width - 1);
                        let sy = (y * 2 + dy).min(last_height - 1);
                        let at = (sy as usize * last_width as usize + sx as usize) * 4;
                        let texel = decode_texel(&last_rgba[at..at + 4], source.srgb, table);
                        for (s, t) in sum.iter_mut().zip(texel) {
                            *s += t * 0.25;
                        }
                    }
                    if source.srgb {
                        rgba.extend(sum[..3].iter().map(|v| srgb_encode(table, *v)));
                    } else {
                        rgba.extend(sum[..3].iter().map(|v| unorm8(*v)));
                    }
                    rgba.push(unorm8(sum[3]));
                }
            }
            mips.push(TextureLevel {
                width,
                height,
                rgba,
            });
        }
        Self { source, mips }
    }

    pub fn level_count(&self) -> usize {
        1 + self.mips.len()
    }

    /// The size and texels of `level`.
    pub fn level(&self, level: usize) -> (u32, u32, &[u8]) {
        match level.checked_sub(1) {
            None => (self.source.width, self.source.height, &self.source.rgba),
            Some(mip) => {
                let l = &self.mips[mip];
                (l.width, l.height, &l.rgba)
            }
        }
    }

    /// The level whose texels are about the size of a sample, for a triangle that covers
    /// `uv_area` of the texture and `sample_area` samples.
    pub fn level_for(&self, uv_area: f64, sample_area: f64) -> usize {
        let mut texels_a_sample =
            uv_area * f64::from(self.source.width) * f64::from(self.source.height)
                / sample_area.max(1e-12);
        let mut level = 0;
        while texels_a_sample >= 4.0 && level + 1 < self.level_count() {
            texels_a_sample /= 4.0;
            level += 1;
        }
        level
    }

    /// A bilinear sample at `uv`, wrapping, as linear RGBA.
    pub fn sample(&self, level: usize, uv: [f32; 2], table: &[f32; 256]) -> [f32; 4] {
        let (width, height, rgba) = self.level(level);
        let axis = |coord: f32, size: u32| {
            let coord = if coord.is_finite() { coord } else { 0.0 };
            let at = (coord - coord.floor()) * size as f32 - 0.5;
            let low = at.floor();
            let size = size as i64;
            let wrap = |i: i64| i.rem_euclid(size) as u32;
            (wrap(low as i64), wrap(low as i64 + 1), at - low)
        };
        let (x0, x1, fx) = axis(uv[0], width);
        let (y0, y1, fy) = axis(uv[1], height);
        let texel = |x: u32, y: u32| {
            let at = (y as usize * width as usize + x as usize) * 4;
            decode_texel(&rgba[at..at + 4], self.source.srgb, table)
        };
        let (a, b, c, d) = (texel(x0, y0), texel(x1, y0), texel(x0, y1), texel(x1, y1));
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bottom = c[i] + (d[i] - c[i]) * fx;
            top + (bottom - top) * fy
        })
    }
}

pub fn decode_texel(rgba: &[u8], srgb: bool, table: &[f32; 256]) -> [f32; 4] {
    let channel = |v: u8| {
        if srgb {
            table[usize::from(v)]
        } else {
            f32::from(v) / 255.0
        }
    };
    [
        channel(rgba[0]),
        channel(rgba[1]),
        channel(rgba[2]),
        f32::from(rgba[3]) / 255.0,
    ]
}
