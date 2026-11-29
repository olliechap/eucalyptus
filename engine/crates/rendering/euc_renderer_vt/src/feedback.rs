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
            .chunks_exact(2)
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
