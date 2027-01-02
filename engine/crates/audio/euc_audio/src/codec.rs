//! Encoded media (AUD-01, APIPE-08): the [`StreamDecoder`] seam that streamed media is decoded
//! through on kernel jobs, never on the device thread, over `euc_audio_codec`'s codecs: 16-bit
//! PCM, IMA ADPCM (which the mixer can also decode as a voice plays it) and Opus. The `EAM1`
//! container and the codecs live in `euc_audio_codec`, shared with the cook; this module maps
//! their errors to [`AudioError::Decode`].

use std::sync::Arc;

pub(crate) use euc_audio_codec::{decode_adpcm_block, media_data};
pub use euc_audio_codec::{
    no_opus_reason, opus_decodes, MediaCodec, StreamFormat, ADPCM_BLOCK_FRAMES, NO_OPUS,
    NO_WEBCODECS, OPUS, WEB_OPUS,
};
use euc_audio_codec::{CodecError, OpusStream, HEADER_BYTES};

use crate::AudioError;

/// Decodes one stream of media. Implementations may allocate: they run on kernel jobs or the
/// game thread, never on the device thread.
pub trait StreamDecoder: Send + 'static {
    fn format(&self) -> StreamFormat;
    /// Fills `out` with interleaved samples, whole frames only, and returns the frames
    /// written. `Ok(0)` is the end of the media. `decode` must return the same frames however
    /// `out` is sized; the soak's bit-identical guarantee depends on it.
    fn decode(&mut self, out: &mut [f32]) -> Result<usize, AudioError>;
    /// The next decode starts at `frame`, to the sample.
    fn seek(&mut self, frame: u64) -> Result<(), AudioError>;
    /// After [`StreamDecoder::decode`] returned no frames: `true` when they are still being
    /// decoded rather than the media having ended. Only a browser's Opus decoder, WebCodecs,
    /// answers later (AUD-20); every other decoder decodes as it is asked.
    fn waiting(&self) -> bool {
        false
    }
    /// How far ahead the stream's ring is kept, when that must be less than
    /// [`crate::AudioConfig::stream_buffer_ms`] ([`crate::SoundSource::lead_ms`]).
    fn lead_ms(&self) -> Option<u32> {
        None
    }
    /// Keeps at least `frames` decoding ahead of what has been read, for a decoder that answers
    /// later: a stream sets its ring's length, so decoding runs a ring ahead of the mixer.
    fn set_lead(&mut self, _frames: usize) -> Result<(), AudioError> {
        Ok(())
    }
}

fn decode_error(err: CodecError) -> AudioError {
    AudioError::Decode(err.0)
}

fn bad(why: &str) -> AudioError {
    AudioError::Decode(why.to_string())
}

/// Reads and checks encoded media's header, including that the data is all there. Opus media
/// is checked whole (its seek index and every packet length) before anything is allocated.
pub fn media_format(bytes: &[u8]) -> Result<StreamFormat, AudioError> {
    euc_audio_codec::media_format(bytes).map_err(decode_error)
}

/// Encodes interleaved samples (1 or 2 channels) as PCM16 or IMA ADPCM. Opus media comes from
/// the cook.
pub fn encode_media(
    codec: MediaCodec,
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
) -> Result<Vec<u8>, AudioError> {
    euc_audio_codec::encode_media(codec, samples, channels, sample_rate).map_err(decode_error)
}

/// Decodes all of encoded media to interleaved f32: at most
/// `euc_audio_codec::MAX_WHOLE_DECODE_SAMPLES` samples, as the codec's own whole decode (AUD-17).
/// The declared length is not reserved up front, since an Opus packet can be 3 bytes for 960
/// frames: the output grows by what decodes, a second of frames at a time, its capacity
/// doubling but never past the declared length (AUD-21). Media that ends before its declared
/// length is refused.
///
/// Opus in a browser build is native-only here: WebCodecs answers on later frames, which this
/// call cannot wait for, so it refuses Opus whose decoder has not answered, saying so (AUD-23).
/// A browser game loads Opus with [`crate::AudioEngine::load_media_encoded`], which decodes it
/// at load across frames (AUD-20), or streams it.
pub fn decode_media(bytes: &[u8]) -> Result<(Vec<f32>, StreamFormat), AudioError> {
    decode_media_held(bytes, None)
}

/// Opus that has not answered when a whole decode asks for more (AUD-23).
pub(crate) const WHOLE_DECODE_WAITING: &str = "Opus decodes later in a browser (WebCodecs), so \
    decode_media cannot decode it at once; load it with AudioEngine::load_media_encoded, which \
    decodes it across frames, or stream it";

/// [`decode_media`] with Opus answered later through `gate` when one is given, as a browser's
/// WebCodecs does (tests only).
pub(crate) fn decode_media_held(
    bytes: &[u8],
    gate: Option<&OpusGate>,
) -> Result<(Vec<f32>, StreamFormat), AudioError> {
    let format = media_format(bytes)?;
    let total = usize::try_from(format.frames)
        .ok()
        .and_then(|f| f.checked_mul(format.channels))
        .filter(|&n| n <= euc_audio_codec::MAX_WHOLE_DECODE_SAMPLES)
        .ok_or_else(|| bad("media too long to decode at once; stream it"))?;
    let mut decoder = open_decoder_held(Arc::from(bytes), gate)?;
    let step = euc_audio_codec::FRAME_SAMPLES
        * usize::from(euc_audio_codec::SEEK_INTERVAL)
        * format.channels;
    let mut out: Vec<f32> = Vec::new();
    let mut buf = vec![0.0; step.min(total)];
    while out.len() < total {
        let room = (total - out.len()).min(buf.len());
        match decoder.decode(&mut buf[..room])? {
            0 if decoder.waiting() => return Err(bad(WHOLE_DECODE_WAITING)),
            0 => return Err(bad("media ended before its declared length")),
            n => {
                let need = out.len() + n * format.channels;
                if need > out.capacity() {
                    let grown = (2 * out.capacity()).max(step).max(need).min(total);
                    out.reserve_exact(grown - out.len());
                }
                out.extend_from_slice(&buf[..n * format.channels]);
            }
        }
    }
    Ok((out, format))
}

/// A decoder for encoded media, by the codec its header names.
pub fn open_decoder(bytes: Arc<[u8]>) -> Result<Box<dyn StreamDecoder>, AudioError> {
    open_decoder_held(bytes, None)
}

/// Packets an engine's Opus decoders may still answer with, when a test has them answer later
/// as a browser's WebCodecs does ([`crate::AudioEngine::answer_opus_later`]).
pub(crate) type OpusGate = Arc<std::sync::atomic::AtomicU64>;

/// [`open_decoder`], with Opus answered later through `gate` when one is given (tests only;
/// without libopus there is no gate).
pub(crate) fn open_decoder_held(
    bytes: Arc<[u8]>,
    gate: Option<&OpusGate>,
) -> Result<Box<dyn StreamDecoder>, AudioError> {
    let format = media_format(&bytes)?;
    #[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
    if let (Some(gate), MediaCodec::Opus) = (gate, format.codec) {
        let decoder = euc_audio_codec::HeldOpus::with_gate(format.channels, Arc::clone(gate))
            .map_err(decode_error)?;
        return Ok(Box::new(HeldDecoder {
            stream: euc_audio_codec::AsyncOpus::with_decoder(bytes, decoder)
                .map_err(decode_error)?,
            format,
        }));
    }
    #[cfg(not(all(feature = "opus", not(target_arch = "wasm32"))))]
    let _ = gate;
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
        MediaCodec::Opus => Box::new(OpusDecoder {
            stream: OpusStream::open(bytes).map_err(decode_error)?,
            format,
        }),
        _ => return Err(bad("a codec this build cannot decode")),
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
            *o = f32::from(i16::from_le_bytes([s[0], s[1]])) / euc_audio_codec::PCM16_SCALE;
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
                )
                .map_err(decode_error)?;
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

struct OpusDecoder {
    stream: OpusStream,
    format: StreamFormat,
}

impl StreamDecoder for OpusDecoder {
    fn format(&self) -> StreamFormat {
        self.format
    }

    fn decode(&mut self, out: &mut [f32]) -> Result<usize, AudioError> {
        self.stream.decode(out).map_err(decode_error)
    }

    fn seek(&mut self, frame: u64) -> Result<(), AudioError> {
        self.stream.seek(frame).map_err(decode_error)
    }

    fn waiting(&self) -> bool {
        self.stream.waiting()
    }

    fn set_lead(&mut self, frames: usize) -> Result<(), AudioError> {
        self.stream.set_lead(frames).map_err(decode_error)
    }
}

/// Opus answered later through a test's gate, as a browser's WebCodecs answers.
#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
struct HeldDecoder {
    stream: euc_audio_codec::AsyncOpus<euc_audio_codec::HeldOpus>,
    format: StreamFormat,
}

#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
impl StreamDecoder for HeldDecoder {
    fn format(&self) -> StreamFormat {
        self.format
    }

    fn decode(&mut self, out: &mut [f32]) -> Result<usize, AudioError> {
        self.stream.decode(out).map_err(decode_error)
    }

    fn seek(&mut self, frame: u64) -> Result<(), AudioError> {
        self.stream.seek(frame).map_err(decode_error)
    }

    fn waiting(&self) -> bool {
        self.stream.waiting()
    }

    fn set_lead(&mut self, frames: usize) -> Result<(), AudioError> {
        self.stream.set_lead(frames).map_err(decode_error)
    }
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

    /// AUD-23 (the AUD-21 review's N1): a decoder that answers later, as WebCodecs does, is
    /// refused with a message that names the browser's path, not as media that ended early.
    #[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
    #[test]
    fn a_whole_decode_of_opus_that_answers_later_names_the_browser_path() {
        let pcm = test_signal(4_800, 1);
        let settings = euc_audio_codec::OpusEncodeSettings {
            kbps: 64,
            signal: euc_audio_codec::OpusSignal::Music,
            lsb_depth: 16,
        };
        let bytes = euc_audio_codec::encode_opus(&pcm, 1, None, settings).unwrap();
        // Nothing let out yet: the decoder is waiting.
        let gate = OpusGate::default();
        let Err(AudioError::Decode(why)) = decode_media_held(&bytes, Some(&gate)) else {
            panic!("a waiting decoder is refused");
        };
        assert_eq!(why, WHOLE_DECODE_WAITING);
        assert!(
            why.contains("browser") && why.contains("load_media_encoded"),
            "{why}"
        );
        // The native path decodes the same media whole.
        let (samples, format) = decode_media(&bytes).unwrap();
        assert_eq!(samples.len() as u64, format.frames);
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
