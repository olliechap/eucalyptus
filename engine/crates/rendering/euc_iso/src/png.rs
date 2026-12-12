//! PNG of any RGBA8 buffer (ISO-46), for a game's tests and agents that save what they drew
//! (a figure sheet, a composite over an [`IsoFrame`](crate::IsoFrame), a picture of their own)
//! with no GPU, window or browser. [`IsoFrame::to_png`](crate::IsoFrame::to_png) goes through
//! it. Needs the `png` feature.

use image::ImageEncoder;

/// Why [`encode`] made no PNG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PngError {
    /// The width or height is 0: PNG has no empty image.
    Empty,
    /// The buffer is not `width × height × 4` bytes.
    Length { expected: usize, actual: usize },
    /// The scaled image is too large to hold in memory or to describe in PNG.
    TooLarge,
    /// The encoder failed.
    Encode(String),
}

impl std::fmt::Display for PngError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("a PNG needs at least one pixel"),
            Self::Length { expected, actual } => {
                write!(
                    f,
                    "an RGBA8 buffer of {expected} bytes expected, got {actual}"
                )
            }
            Self::TooLarge => f.write_str("the scaled image is too large"),
            Self::Encode(e) => write!(f, "PNG encoding failed: {e}"),
        }
    }
}

impl std::error::Error for PngError {}

/// The most [`encode`] scales a picture by.
pub const MAX_SCALE: u32 = 8;

/// `rgba` (RGBA8 rows, `width` × `height` pixels) as a PNG, scaled up `scale` times by
/// repeating pixels (nearest neighbour). `scale` is clamped to 1 to [`MAX_SCALE`]. An empty
/// size or a buffer of the wrong length is an error, never a panic.
pub fn encode(rgba: &[u8], width: u32, height: u32, scale: u32) -> Result<Vec<u8>, PngError> {
    if width == 0 || height == 0 {
        return Err(PngError::Empty);
    }
    let (w, h) = (width as usize, height as usize);
    let expected = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .ok_or(PngError::TooLarge)?;
    if rgba.len() != expected {
        return Err(PngError::Length {
            expected,
            actual: rgba.len(),
        });
    }
    let k = scale.clamp(1, MAX_SCALE);
    let (out_w, out_h) = (
        width.checked_mul(k).ok_or(PngError::TooLarge)?,
        height.checked_mul(k).ok_or(PngError::TooLarge)?,
    );
    let scaled;
    let pixels = if k == 1 {
        rgba
    } else {
        let k = k as usize;
        let len = expected.checked_mul(k * k).ok_or(PngError::TooLarge)?;
        let mut out = Vec::with_capacity(len);
        for row in rgba.chunks_exact(w * 4) {
            let start = out.len();
            for px in row.as_chunks::<4>().0 {
                for _ in 0..k {
                    out.extend_from_slice(px);
                }
            }
            for _ in 1..k {
                out.extend_from_within(start..start + w * k * 4);
            }
        }
        scaled = out;
        &scaled[..]
    };
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(pixels, out_w, out_h, image::ExtendedColorType::Rgba8)
        .map_err(|e| PngError::Encode(e.to_string()))?;
    Ok(png)
}
