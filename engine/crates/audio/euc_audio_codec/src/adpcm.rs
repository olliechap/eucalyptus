//! IMA ADPCM: 4 bits a sample in blocks of [`ADPCM_BLOCK_FRAMES`], which the mixer decodes on
//! the device thread as a voice plays (moved from `euc_audio` unchanged, APIPE-08).

use crate::to_i16;

/// Frames in one ADPCM block per channel: the header's sample and 504 four-bit codes.
pub const ADPCM_BLOCK_FRAMES: usize = 505;
/// Bytes in one ADPCM block per channel: 2 for the sample, 1 for the step index, 1 reserved,
/// 252 of codes.
pub const ADPCM_CHANNEL_BYTES: usize = 256;

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX_STEP: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

#[derive(Clone, Copy)]
struct Ima {
    predictor: i32,
    index: i32,
}

impl Ima {
    fn decode(&mut self, code: u8) -> i16 {
        let step = STEPS[self.index as usize];
        let mut diff = step >> 3;
        if code & 4 != 0 {
            diff += step;
        }
        if code & 2 != 0 {
            diff += step >> 1;
        }
        if code & 1 != 0 {
            diff += step >> 2;
        }
        if code & 8 != 0 {
            self.predictor -= diff;
        } else {
            self.predictor += diff;
        }
        self.predictor = self.predictor.clamp(-32768, 32767);
        self.index = (self.index + INDEX_STEP[usize::from(code)]).clamp(0, 88);
        self.predictor as i16
    }

    /// The code whose decode lands nearest `sample`, applied.
    fn encode(&mut self, sample: i32) -> u8 {
        let mut best = (u32::MAX, 0u8);
        for code in 0..16u8 {
            let mut trial = *self;
            let error = (i32::from(trial.decode(code)) - sample).unsigned_abs();
            if error < best.0 {
                best = (error, code);
            }
        }
        self.decode(best.1);
        best.1
    }
}

pub(crate) fn encode_adpcm(samples: &[f32], channels: usize, out: &mut Vec<u8>) {
    let frames = samples.len() / channels;
    let mut state = [Ima {
        predictor: 0,
        index: 0,
    }; 2];
    for first in (0..frames).step_by(ADPCM_BLOCK_FRAMES) {
        for (c, st) in state.iter_mut().enumerate().take(channels) {
            let at = |f: usize| -> i32 {
                if f < frames {
                    i32::from(to_i16(samples[f * channels + c]))
                } else {
                    0
                }
            };
            st.predictor = at(first);
            out.extend((st.predictor as i16).to_le_bytes());
            out.push(st.index as u8);
            out.push(0);
            for pair in 0..(ADPCM_BLOCK_FRAMES - 1) / 2 {
                let f = first + 1 + pair * 2;
                let lo = st.encode(at(f));
                let hi = st.encode(at(f + 1));
                out.push(lo | (hi << 4));
            }
        }
    }
}

/// Decodes ADPCM block `block` into `out`, interleaved: `channels` samples for each of up to
/// [`ADPCM_BLOCK_FRAMES`] frames. Returns the frames written, 0 past the end or when the block's
/// bytes are missing. An `out` shorter than the block's frames is refused rather than a panic
/// (APIPE-34, item 9). No allocation, so the mixer calls it on the device thread; `data` is the
/// media's bytes after the header.
pub fn decode_adpcm_block(
    data: &[u8],
    channels: usize,
    frames: u64,
    block: usize,
    out: &mut [f32],
) -> Result<usize, crate::CodecError> {
    let first = block as u64 * ADPCM_BLOCK_FRAMES as u64;
    if first >= frames {
        return Ok(0);
    }
    let count = (frames - first).min(ADPCM_BLOCK_FRAMES as u64) as usize;
    if out.len() < count * channels {
        return Err(crate::CodecError(format!(
            "an ADPCM block needs {} samples; the buffer holds {}",
            count * channels,
            out.len()
        )));
    }
    let block_bytes = ADPCM_CHANNEL_BYTES * channels;
    let Some(bytes) = data.get(block * block_bytes..(block + 1) * block_bytes) else {
        return Ok(0);
    };
    for c in 0..channels {
        let b = &bytes[c * ADPCM_CHANNEL_BYTES..(c + 1) * ADPCM_CHANNEL_BYTES];
        let mut st = Ima {
            predictor: i32::from(i16::from_le_bytes([b[0], b[1]])),
            index: i32::from(b[2]).min(88),
        };
        let scale = 1.0 / crate::PCM16_SCALE;
        out[c] = st.predictor as f32 * scale;
        for f in 1..count {
            let byte = b[4 + (f - 1) / 2];
            let code = if f % 2 == 1 { byte & 15 } else { byte >> 4 };
            out[f * channels + c] = f32::from(st.decode(code)) * scale;
        }
    }
    Ok(count)
}
