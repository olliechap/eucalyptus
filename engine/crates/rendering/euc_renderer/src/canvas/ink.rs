//! Ink layers and the built-in soft disc.

use super::{CanvasBlend, CanvasQuad};

/// The most ink layers a frame draws; layers past it are skipped.
pub const MAX_INK_LAYERS: usize = 8;

/// Stamps max-composited into a canvas-sized coverage mask, then drawn once in one colour, so
/// overlapping stamps never darken (or brighten) twice.
#[derive(Clone, Debug, PartialEq)]
pub struct InkLayer {
    /// Linear RGBA; its alpha scales the coverage.
    pub colour: [f32; 4],
    /// `Alpha` unless set.
    pub blend: CanvasBlend,
    /// Draws just before `quads[before]`; `quads.len()` (or more) draws after every lit quad,
    /// still before the grade and the HUD. Layers with the same index draw in the order added.
    pub before: usize,
    /// Coverage of a stamp is its texel alpha times its tint's alpha. The tint's colour and the
    /// stamp's blend are ignored; the transform, flips, size and pivot apply.
    pub stamps: Vec<CanvasQuad>,
}

impl InkLayer {
    pub fn new(colour: [f32; 4], before: usize) -> Self {
        Self {
            colour,
            blend: CanvasBlend::Alpha,
            before,
            stamps: Vec::new(),
        }
    }

    pub fn stamp(&mut self, quad: CanvasQuad) {
        self.stamps.push(quad);
    }
}

/// The built-in soft disc's side, in texels.
pub const SOFT_DISC_SIZE: u32 = 32;

/// White, with alpha `1 - smoothstep(0, 1, d)` for `d` the distance from a texel's centre to the
/// disc's centre over the radius (`SOFT_DISC_SIZE / 2`), as sRGB RGBA8 rounded to the nearest byte.
pub fn soft_disc_rgba() -> Vec<u8> {
    let r = SOFT_DISC_SIZE as f32 * 0.5;
    let mut rgba = Vec::with_capacity((SOFT_DISC_SIZE * SOFT_DISC_SIZE * 4) as usize);
    for y in 0..SOFT_DISC_SIZE {
        for x in 0..SOFT_DISC_SIZE {
            let (dx, dy) = (x as f32 + 0.5 - r, y as f32 + 0.5 - r);
            let d = ((dx * dx + dy * dy).sqrt() / r).clamp(0.0, 1.0);
            let alpha = 1.0 - d * d * (3.0 - 2.0 * d);
            rgba.extend_from_slice(&[255, 255, 255, (alpha * 255.0).round() as u8]);
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_disc_is_symmetric_and_fades_to_zero() {
        let rgba = soft_disc_rgba();
        let n = SOFT_DISC_SIZE;
        assert_eq!(rgba.len(), (n * n * 4) as usize);
        let a = |x: u32, y: u32| rgba[((y * n + x) * 4 + 3) as usize];
        for y in 0..n {
            for x in 0..n {
                assert_eq!(a(x, y), a(n - 1 - x, y), "flip x at ({x}, {y})");
                assert_eq!(a(x, y), a(x, n - 1 - y), "flip y at ({x}, {y})");
                assert_eq!(a(x, y), a(y, x), "transpose at ({x}, {y})");
            }
        }
        // The centre is opaque to within rounding, the corners and the edge midpoints clear.
        assert!(a(n / 2, n / 2) >= 250, "{}", a(n / 2, n / 2));
        for (x, y) in [(0, 0), (n - 1, 0), (0, n - 1), (n - 1, n - 1)] {
            assert_eq!(a(x, y), 0);
        }
        assert!(a(0, n / 2) < 8);
        // It falls off monotonically from the centre.
        for x in n / 2..n - 1 {
            assert!(a(x, n / 2) >= a(x + 1, n / 2));
        }
        assert!(rgba.chunks(4).all(|p| p[..3] == [255, 255, 255]));
    }
}
