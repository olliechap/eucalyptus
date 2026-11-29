//! Feedback words and their analysis.
//!
//! The feedback pass writes two `u32`s a pixel: the texture's id plus one (0 where no virtual
//! texture was drawn), and `mip << 28 | y << 14 | x`, the page the pixel's finer trilinear level
//! falls in. Read as one `u64`, that orders exactly as [`PageKey`] does, so analysis is a sort
//! and a run count.

use crate::layout::{PageKey, VirtualTextureId};

/// The two words the feedback pass writes for a page.
pub fn pack_feedback(vt: VirtualTextureId, mip: u8, x: u32, y: u32) -> [u32; 2] {
    [
        vt.0.wrapping_add(1),
        (u32::from(mip) << 28) | ((y & 0x3fff) << 14) | (x & 0x3fff),
    ]
}

/// The page two feedback words name; `None` for a pixel with no virtual texture.
pub fn unpack_feedback(words: [u32; 2]) -> Option<PageKey> {
    let vt = words[0].checked_sub(1)?;
    let w = words[1];
    Some(PageKey {
        vt: VirtualTextureId(vt),
        mip: (w >> 28) as u8,
        y: ((w >> 14) & 0x3fff) as u16,
        x: (w & 0x3fff) as u16,
    })
}

/// Reduces a frame of feedback words (pairs, as read back) to each page asked for and the
/// pixels that asked for it, in key order. Pixels with no virtual texture are skipped; an odd
/// trailing word is ignored. `scratch` is reused between frames.
pub fn analyse_feedback(words: &[u32], scratch: &mut Vec<u64>, out: &mut Vec<(PageKey, u32)>) {
    scratch.clear();
    out.clear();
    scratch.extend(
        words
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|w| w[0] != 0)
            .map(|w| (u64::from(w[0]) << 32) | u64::from(w[1])),
    );
    scratch.sort_unstable();
    let mut i = 0;
    while i < scratch.len() {
        let word = scratch[i];
        let run = scratch[i..].iter().take_while(|&&w| w == word).count();
        let key = unpack_feedback([(word >> 32) as u32, word as u32]).expect("non-zero id");
        out.push((key, run as u32));
        i += run;
    }
}

/// The radical inverse of `i` in `base`: a Halton sequence's coordinate.
fn halton(mut i: u64, base: u64) -> f32 {
    let mut f = 1.0f32;
    let mut r = 0.0f32;
    while i > 0 {
        f /= base as f32;
        r += f * (i % base) as f32;
        i /= base;
    }
    r
}

/// Where in its block the feedback pass samples in `frame`, in feedback pixels from the
/// pixel's centre, each in -0.5..0.5. A feedback pixel stands for `scale × scale` view pixels;
/// sampling one spot of the block would never ask for a page that only the others see, so the
/// spot moves each frame along a Halton (2, 3) sequence of `scale²` points and the requests of
/// recent frames together cover the block.
pub fn feedback_jitter(frame: u64, scale: u32) -> [f32; 2] {
    let n = u64::from(scale.max(1)) * u64::from(scale.max(1));
    let i = frame % n + 1;
    [halton(i, 2) - 0.5, halton(i, 3) - 0.5]
}

/// The pixel of each `scale × scale` block that writes the resolve's feedback in `frame`: the
/// pixel under the feedback pass's sample spot this frame (REND-39). That pass adds
/// [`feedback_jitter`] to clip space ([`crate::FeedbackTarget::clip_jitter`]), which moves the
/// geometry right and up under a fixed pixel centre, so it samples the block `0.5 - x` across
/// and `0.5 + y` down. Over `scale²` frames the resolve asks for what the feedback pass would,
/// from a pixel centre at most half a pixel from its spot.
pub fn resolve_feedback_phase(frame: u64, scale: u32) -> [u32; 2] {
    let scale = scale.max(1);
    let [x, y] = feedback_jitter(frame, scale);
    let pixel = |spot: f32| ((spot * scale as f32) as u32).min(scale - 1);
    [pixel(0.5 - x), pixel(0.5 + y)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_resolve_phase_is_the_pixel_under_the_feedback_spot() {
        for scale in [4u32, 8, 16] {
            let mut cells = std::collections::BTreeSet::new();
            for frame in 0..u64::from(scale * scale) {
                let [px, py] = resolve_feedback_phase(frame, scale);
                assert!(px < scale && py < scale);
                let [jx, jy] = feedback_jitter(frame, scale);
                // The spot, in pixels from the block's corner, lies in the pixel.
                let (sx, sy) = ((0.5 - jx) * scale as f32, (0.5 + jy) * scale as f32);
                assert!((px as f32..px as f32 + 1.0).contains(&sx), "{sx} {px}");
                assert!((py as f32..py as f32 + 1.0).contains(&sy), "{sy} {py}");
                cells.insert((px, py));
            }
            // scale² frames of Halton (2, 3) land in most of the block's pixels.
            assert!(
                4 * cells.len() as u32 >= 3 * scale * scale,
                "scale {scale}: {cells:?}"
            );
        }
    }

    #[test]
    fn words_round_trip_and_sort_as_keys() {
        let a = PageKey::new(VirtualTextureId(0), 3, 5, 9);
        let b = PageKey::new(VirtualTextureId(0), 3, 6, 2);
        let c = PageKey::new(VirtualTextureId(1), 0, 0, 0);
        for k in [a, b, c] {
            let w = pack_feedback(k.vt, k.mip, k.x.into(), k.y.into());
            assert_eq!(unpack_feedback(w), Some(k));
        }
        let mut words = Vec::new();
        for k in [c, a, b, a, c, c] {
            words.extend(pack_feedback(k.vt, k.mip, k.x.into(), k.y.into()));
        }
        words.extend([0, 0, 0]);
        let mut out = Vec::new();
        analyse_feedback(&words, &mut Vec::new(), &mut out);
        assert_eq!(out, vec![(b, 1), (a, 2), (c, 3)]);
    }

    #[test]
    fn jitter_covers_the_block_and_repeats() {
        let mut cells = std::collections::BTreeSet::new();
        for frame in 0..16 {
            let [x, y] = feedback_jitter(frame, 4);
            assert!((-0.5..0.5).contains(&x) && (-0.5..0.5).contains(&y));
            cells.insert(((x + 0.5) * 4.0) as u32 * 4 + ((y + 0.5) * 4.0) as u32);
        }
        // 16 frames on a 4 x 4 block land in most of its cells.
        assert!(cells.len() >= 12, "{cells:?}");
        assert_eq!(feedback_jitter(3, 4), feedback_jitter(19, 4));
    }
}
