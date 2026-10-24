//! Encoded media (AUD-01): IMA ADPCM, which the mixer decodes as a voice plays it, and the
//! [`StreamDecoder`] seam that streamed media is decoded through on kernel jobs, never on the
//! device thread. 16-bit PCM and IMA ADPCM prove the seam; the long-form codec is APIPE-08's
//! to add as another [`MediaCodec`] behind the same trait.
//!
//! Encoded media starts with a 20-byte header: `EAM1`, the codec, the channel count, two
//! reserved bytes, the sample rate and the frame count (little-endian), then the data.

use std::sync::Arc;

use crate::AudioError;

/// Frames in one ADPCM block per channel: the header's sample and 504 four-bit codes.
pub const ADPCM_BLOCK_FRAMES: usize = 505;
/// Bytes in one ADPCM block per channel: 2 for the sample, 1 for the step index, 1 reserved,
/// 252 of codes.
const ADPCM_CHANNEL_BYTES: usize = 256;
const HEADER_BYTES: usize = 20;
const MAGIC: [u8; 4] = *b"EAM1";

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX_STEP: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

/// How media is encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediaCodec {
    /// 16-bit PCM.
    Pcm16,
    /// IMA ADPCM, 4 bits a sample, in blocks of [`ADPCM_BLOCK_FRAMES`].
    ImaAdpcm,
}

impl MediaCodec {
    fn id(self) -> u8 {
        match self {
            MediaCodec::Pcm16 => 0,
            MediaCodec::ImaAdpcm => 1,
        }
    }

    fn from_id(id: u8) -> Option<Self> {
        match id {
            0 => Some(MediaCodec::Pcm16),
            1 => Some(MediaCodec::ImaAdpcm),
            _ => None,
        }
    }
}

/// What encoded media holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamFormat {
    pub codec: MediaCodec,
    pub channels: usize,
    pub sample_rate: u32,
    pub frames: u64,
}

/// Decodes one stream of media. Implementations may allocate: they run on kernel jobs or the
/// game thread, never on the device thread.
pub trait StreamDecoder: Send + 'static {
    fn format(&self) -> StreamFormat;
    /// Fills `out` with interleaved samples, whole frames only, and returns the frames
    /// written. `Ok(0)` is the end of the media.
    fn decode(&mut self, out: &mut [f32]) -> Result<usize, AudioError>;
    /// The next decode starts at `frame`, to the sample.
    fn seek(&mut self, frame: u64) -> Result<(), AudioError>;
}

fn bad(why: &str) -> AudioError {
    AudioError::Decode(why.to_string())
}

/// Reads and checks encoded media's header, including that the data is all there.
pub fn media_format(bytes: &[u8]) -> Result<StreamFormat, AudioError> {
    if bytes.len() < HEADER_BYTES || bytes[..4] != MAGIC {
        return Err(bad("not encoded media (no EAM1 header)"));
    }
    let codec = MediaCodec::from_id(bytes[4]).ok_or_else(|| bad("unknown codec"))?;
    let channels = usize::from(bytes[5]);
    let sample_rate = u32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes"));
    let frames = u64::from_le_bytes(bytes[12..20].try_into().expect("8 bytes"));
    if !(1..=2).contains(&channels) || sample_rate == 0 {
        return Err(bad("media must have 1 or 2 channels and a sample rate"));
    }
    let format = StreamFormat {
        codec,
        channels,
        sample_rate,
        frames,
    };
    let need = data_bytes(&format).ok_or_else(|| bad("frame count overflows"))?;
    if (bytes.len() - HEADER_BYTES) as u64 != need {
        return Err(bad("data length does not match the frame count"));
    }
    Ok(format)
}

fn data_bytes(format: &StreamFormat) -> Option<u64> {
    let channels = format.channels as u64;
    match format.codec {
        MediaCodec::Pcm16 => format.frames.checked_mul(channels * 2),
        MediaCodec::ImaAdpcm => format
            .frames
            .div_ceil(ADPCM_BLOCK_FRAMES as u64)
            .checked_mul(channels * ADPCM_CHANNEL_BYTES as u64),
    }
}

/// Encodes interleaved samples (1 or 2 channels).
pub fn encode_media(
    codec: MediaCodec,
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
) -> Result<Vec<u8>, AudioError> {
    if !(1..=2).contains(&channels) || sample_rate == 0 {
        return Err(bad("media must have 1 or 2 channels and a sample rate"));
    }
    let frames = samples.len() / channels;
    let samples = &samples[..frames * channels];
    let mut out = Vec::with_capacity(HEADER_BYTES + samples.len());
    out.extend(MAGIC);
    out.push(codec.id());
    out.push(channels as u8);
    out.extend([0, 0]);
    out.extend(sample_rate.to_le_bytes());
    out.extend((frames as u64).to_le_bytes());
    match codec {
        MediaCodec::Pcm16 => {
            for s in samples {
                out.extend(to_i16(*s).to_le_bytes());
            }
        }
        MediaCodec::ImaAdpcm => encode_adpcm(samples, channels, &mut out),
    }
    Ok(out)
}

fn to_i16(s: f32) -> i16 {
    let s = if s.is_finite() { s } else { 0.0 };
    (s.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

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

fn encode_adpcm(samples: &[f32], channels: usize, out: &mut Vec<u8>) {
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
/// [`ADPCM_BLOCK_FRAMES`] frames. Returns the frames written. No allocation, so the mixer calls
/// it on the device thread; `data` is the media's bytes after the header.
pub(crate) fn decode_adpcm_block(
    data: &[u8],
    channels: usize,
    frames: u64,
    block: usize,
    out: &mut [f32],
) -> usize {
    let first = block as u64 * ADPCM_BLOCK_FRAMES as u64;
    if first >= frames {
        return 0;
    }
    let count = (frames - first).min(ADPCM_BLOCK_FRAMES as u64) as usize;
    let block_bytes = ADPCM_CHANNEL_BYTES * channels;
    let Some(bytes) = data.get(block * block_bytes..(block + 1) * block_bytes) else {
        return 0;
    };
    for c in 0..channels {
        let b = &bytes[c * ADPCM_CHANNEL_BYTES..(c + 1) * ADPCM_CHANNEL_BYTES];
        let mut st = Ima {
            predictor: i32::from(i16::from_le_bytes([b[0], b[1]])),
            index: i32::from(b[2]).min(88),
        };
        let scale = 1.0 / 32767.0;
        out[c] = st.predictor as f32 * scale;
        for f in 1..count {
            let byte = b[4 + (f - 1) / 2];
            let code = if f % 2 == 1 { byte & 15 } else { byte >> 4 };
            out[f * channels + c] = f32::from(st.decode(code)) * scale;
        }
    }
    count
}

/// Decodes all of encoded media to interleaved f32.
pub fn decode_media(bytes: &[u8]) -> Result<(Vec<f32>, StreamFormat), AudioError> {
    let format = media_format(bytes)?;
    let mut decoder = open_decoder(Arc::from(bytes))?;
    let total = usize::try_from(format.frames)
        .ok()
        .and_then(|f| f.checked_mul(format.channels))
        .ok_or_else(|| bad("media too long to decode at once"))?;
    let mut out = vec![0.0; total];
    let mut at = 0;
    while at < total {
        let n = decoder.decode(&mut out[at..])?;
        if n == 0 {
            break;
        }
        at += n * format.channels;
    }
    Ok((out, format))
}

/// A decoder for encoded media, by the codec its header names.
pub fn open_decoder(bytes: Arc<[u8]>) -> Result<Box<dyn StreamDecoder>, AudioError> {
    let format = media_format(&bytes)?;
    Ok(match format.codec {
        MediaCodec::Pcm16 => Box::new(Pcm16Decoder {
            bytes,
            format,
            at: 0,
        }),
        MediaCodec::ImaAdpcm => Box::new(AdpcmDecoder {
            bytes,
            format,
            at: 0,
            block: vec![0.0; ADPCM_BLOCK_FRAMES * format.channels],
            decoded: None,
        }),
    })
}

struct Pcm16Decoder {
    bytes: Arc<[u8]>,
    format: StreamFormat,
    at: u64,
}

impl StreamDecoder for Pcm16Decoder {
    fn format(&self) -> StreamFormat {
        self.format
    }

    fn decode(&mut self, out: &mut [f32]) -> Result<usize, AudioError> {
        let channels = self.format.channels;
        let n = ((out.len() / channels) as u64).min(self.format.frames - self.at) as usize;
        let start = HEADER_BYTES + self.at as usize * channels * 2;
        let data = &self.bytes[start..start + n * channels * 2];
        for (o, s) in out.iter_mut().zip(data.as_chunks::<2>().0) {
            *o = f32::from(i16::from_le_bytes([s[0], s[1]])) / 32767.0;
        }
        self.at += n as u64;
        Ok(n)
    }

    fn seek(&mut self, frame: u64) -> Result<(), AudioError> {
        self.at = frame.min(self.format.frames);
        Ok(())
    }
}

struct AdpcmDecoder {
    bytes: Arc<[u8]>,
    format: StreamFormat,
    at: u64,
    block: Vec<f32>,
    decoded: Option<usize>,
}

impl StreamDecoder for AdpcmDecoder {
    fn format(&self) -> StreamFormat {
        self.format
    }

    fn decode(&mut self, out: &mut [f32]) -> Result<usize, AudioError> {
        let channels = self.format.channels;
        let want = ((out.len() / channels) as u64).min(self.format.frames - self.at) as usize;
        let mut done = 0;
        while done < want {
            let block = (self.at / ADPCM_BLOCK_FRAMES as u64) as usize;
            if self.decoded != Some(block) {
                decode_adpcm_block(
                    &self.bytes[HEADER_BYTES..],
                    channels,
                    self.format.frames,
                    block,
                    &mut self.block,
                );
                self.decoded = Some(block);
            }
            let within = (self.at % ADPCM_BLOCK_FRAMES as u64) as usize;
            let n = (ADPCM_BLOCK_FRAMES - within).min(want - done);
            out[done * channels..(done + n) * channels]
                .copy_from_slice(&self.block[within * channels..(within + n) * channels]);
            done += n;
            self.at += n as u64;
        }
        Ok(done)
    }

    fn seek(&mut self, frame: u64) -> Result<(), AudioError> {
        self.at = frame.min(self.format.frames);
        Ok(())
    }
}

/// The data after the header, for the mixer's resident ADPCM.
pub(crate) fn media_data(bytes: &[u8]) -> &[u8] {
    &bytes[HEADER_BYTES.min(bytes.len())..]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two tones and a slow sweep, at most half scale.
    pub(crate) fn test_signal(frames: usize, channels: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|f| {
                let t = f as f32 / 48_000.0;
                (0..channels).map(move |c| {
                    let sweep = (std::f32::consts::TAU * (110.0 + 400.0 * t) * t).sin();
                    let tone = (std::f32::consts::TAU * (440.0 + 220.0 * c as f32) * t).sin();
                    0.3 * tone + 0.2 * sweep
                })
            })
            .collect()
    }

    fn snr_db(reference: &[f32], decoded: &[f32]) -> f64 {
        let signal: f64 = reference.iter().map(|s| f64::from(*s).powi(2)).sum();
        let noise: f64 = reference
            .iter()
            .zip(decoded)
            .map(|(a, b)| f64::from(a - b).powi(2))
            .sum();
        10.0 * (signal / noise.max(1e-30)).log10()
    }

    #[test]
    fn adpcm_round_trip_snr() {
        for channels in [1, 2] {
            let pcm = test_signal(48_000 + 123, channels);
            let bytes = encode_media(MediaCodec::ImaAdpcm, &pcm, channels, 48_000).unwrap();
            let (back, format) = decode_media(&bytes).unwrap();
            assert_eq!(format.frames, 48_123);
            assert_eq!(back.len(), pcm.len());
            let snr = snr_db(&pcm, &back);
            assert!(snr >= 30.0, "{channels} channels: {snr:.1} dB");
            // About 4.06 bits a sample.
            let bits = (bytes.len() - HEADER_BYTES) as f64 * 8.0 / pcm.len() as f64;
            assert!(bits < 4.1, "{bits}");
        }
    }

    #[test]
    fn decoders_seek_to_the_sample_and_refuse_bad_headers() {
        let pcm = test_signal(3000, 2);
        for codec in [MediaCodec::Pcm16, MediaCodec::ImaAdpcm] {
            let bytes: Arc<[u8]> = encode_media(codec, &pcm, 2, 48_000).unwrap().into();
            let (all, _) = decode_media(&bytes).unwrap();
            let mut decoder = open_decoder(Arc::clone(&bytes)).unwrap();
            decoder.seek(1234).unwrap();
            let mut out = vec![0.0; 600];
            assert_eq!(decoder.decode(&mut out).unwrap(), 300);
            assert_eq!(out[..], all[1234 * 2..1534 * 2], "{codec:?}");
            decoder.seek(2990).unwrap();
            assert_eq!(decoder.decode(&mut out).unwrap(), 10);
            assert_eq!(decoder.decode(&mut out).unwrap(), 0);
            assert!(media_format(&bytes[..bytes.len() - 1]).is_err());
        }
        assert!(media_format(b"RIFF....").is_err());
        let mut bytes = encode_media(MediaCodec::Pcm16, &pcm, 2, 48_000).unwrap();
        bytes[4] = 99;
        assert!(open_decoder(bytes.into()).is_err());
    }
}
