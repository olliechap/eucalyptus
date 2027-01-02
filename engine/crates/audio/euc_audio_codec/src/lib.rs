//! Audio media codecs and the `EAM1` container, shared by the cook (which writes media) and the
//! mixer (which reads it): 16-bit PCM, IMA ADPCM and Opus (APIPE-08 decision). Opus is libopus
//! 1.6.1 through the `opus` crate, a scalar float build pinned in the workspace; this is the
//! only crate that may depend on it, and no `opus` type crosses its API. The decoder sits behind
//! the `opus` feature (on by default, AUD-12), and the encoder and the cook's 48 kHz resampler
//! behind `encode`. A build without `opus` reads Opus headers but refuses to decode them, with
//! [`NO_OPUS`]. A browser build, where libopus cannot build, decodes Opus with the browser's
//! WebCodecs `AudioDecoder` instead (the same `opus` feature on wasm32, AUD-20): there [`OpusStream`] is
//! an [`AsyncOpus`], whose samples arrive on later frames, and a browser without WebCodecs
//! refuses Opus with [`NO_WEBCODECS`].
//!
//! Media starts with a 20-byte header: `EAM1`, the codec id, the channel count, two reserved
//! bytes, the sample rate and the frame count (little-endian), then the codec's data. Codec ids:
//! 0 PCM16, 1 IMA ADPCM, 2 Opus, 3 reserved (QOA), 4–127 engine codecs, 128–255 platform
//! codecs. A build that cannot decode an id refuses the media; nothing falls back silently.

mod adpcm;
mod async_opus;
#[cfg(all(feature = "encode", not(target_arch = "wasm32")))]
mod encode;
mod opus_media;
#[cfg(all(feature = "voice", not(target_arch = "wasm32")))]
mod voice;
#[cfg(all(feature = "opus", target_arch = "wasm32"))]
mod webcodecs;

#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
pub use async_opus::HeldOpus;
pub use async_opus::{packet_shape, AsyncOpus, PacketDecoder, DEFAULT_LEAD_FRAMES};
#[cfg(all(feature = "opus", target_arch = "wasm32"))]
pub use webcodecs::WebCodecs;

pub use adpcm::{decode_adpcm_block, ADPCM_BLOCK_FRAMES, ADPCM_CHANNEL_BYTES};
#[cfg(all(feature = "encode", not(target_arch = "wasm32")))]
pub use encode::{
    encode_opus, host_math_fingerprint, resample_to_48k, OpusEncodeSettings, OpusSignal,
};

#[cfg(all(feature = "voice", not(target_arch = "wasm32")))]
pub use voice::{VoiceDecoder, VoiceEncodeSettings, VoiceEncoder};

/// Samples in one voice packet: 20 ms at 48 kHz.
pub const VOICE_FRAME: usize = FRAME_SAMPLES;
/// The largest voice packet the voice encoder makes, in bytes: 20 ms at 64 kbit/s, the most
/// it may be asked for.
pub const MAX_VOICE_PACKET_BYTES: usize = 160;

/// Whether `packet` is one the voice encoder could have made: 20 ms, mono, one frame, no longer than
/// [`MAX_VOICE_PACKET_BYTES`]. Needs no decoder, so a server that only passes voice on can ask.
pub fn is_voice_packet(packet: &[u8]) -> bool {
    packet.len() <= MAX_VOICE_PACKET_BYTES
        && packet.first().is_some_and(|toc| toc & 3 == 0)
        && packet_shape(packet) == Some((VOICE_FRAME, false))
}

/// The lowest and highest sample rates media may have: the resampler's source range. A header
/// outside it is refused, so a few bytes cannot size a stream's ring by a rate of `u32::MAX`
/// (AUD-15).
pub const MIN_SOURCE_RATE: u32 = 8_000;
pub const MAX_SOURCE_RATE: u32 = 192_000;

/// The most samples (frames times channels) [`decode_media`] decodes at once: 48,000 × 256,
/// a little over two minutes of 48 kHz stereo, 49 MB of `f32`, so a whole decode's largest
/// allocation stays under the 64 MiB one input may cause. Longer media streams
/// (`load_media_streamed`) instead of decoding whole (AUD-17).
pub const MAX_WHOLE_DECODE_SAMPLES: usize = 48_000 * 256;

/// The audio module's cook settings (`audio-engine.settings.ron`), which the cook reads to pick
/// a sound's codec and bitrate.
pub mod setting_keys {
    pub const OPUS_MIN_MS: &str = "snd.opus_min_ms";
    pub const OPUS_MUSIC_KBPS: &str = "snd.opus_music_kbps";
    pub const OPUS_AMBIENCE_KBPS: &str = "snd.opus_ambience_kbps";
    pub const OPUS_DIALOGUE_KBPS: &str = "snd.opus_dialogue_kbps";
    pub const OPUS_SFX_KBPS: &str = "snd.opus_sfx_kbps";
    /// Whether the cook may write Opus at all (AUD-12): `false` keeps a game Opus-free.
    pub const COOK_OPUS: &str = "snd.cook_opus";
}

/// Whether this build links libopus (the `opus` feature). A browser build may still decode Opus
/// through WebCodecs: [`opus_decodes`] says whether this one can.
pub const OPUS: bool = cfg!(all(feature = "opus", not(target_arch = "wasm32")));

/// Whether this is a browser build that decodes Opus through WebCodecs (the `opus` feature on
/// wasm32, where libopus cannot build).
pub const WEB_OPUS: bool = cfg!(all(feature = "opus", target_arch = "wasm32"));

/// Whether this build, here, can decode Opus: with libopus always; in a browser build when the
/// page has WebCodecs' `AudioDecoder`.
pub fn opus_decodes() -> bool {
    #[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
    return true;
    #[cfg(all(feature = "opus", target_arch = "wasm32"))]
    return webcodecs::available();
    #[allow(unreachable_code)]
    false
}

/// Why Opus media is refused where [`opus_decodes`] is `false`.
pub fn no_opus_reason() -> &'static str {
    if WEB_OPUS {
        NO_WEBCODECS
    } else {
        NO_OPUS
    }
}

/// What decoding Opus media says in a browser without WebCodecs' `AudioDecoder` (AUD-20).
pub const NO_WEBCODECS: &str =
    "Opus media needs the browser's WebCodecs AudioDecoder, which this browser does not have; \
     Opus sounds are refused and the rest plays";

/// What decoding Opus media says in a build without the `opus` feature.
pub const NO_OPUS: &str =
    "Opus media needs the `opus` feature of euc_audio_codec (on by default); this build has no \
     Opus decoder";
pub use opus_media::{
    OpusInfo, OpusStream, FRAME_SAMPLES, LOOP_ENTRY_PREROLL_PACKETS, MAX_PACKET_BYTES,
    OPUS_EXTENSION_BYTES, OPUS_RATE, SEEK_INTERVAL, SEEK_PREROLL_PACKETS,
};

/// Bytes in the `EAM1` header.
pub const HEADER_BYTES: usize = 20;
pub const MAGIC: [u8; 4] = *b"EAM1";

/// The libopus this crate is pinned to, as `opus_get_version_string` gives it.
pub const LIBOPUS_VERSION: &str = "libopus 1.6.1";

/// What decides encoded media bytes besides the input and the settings: the library, its build,
/// the container and encoder parameter versions, the resampler, and PCM16's full scale (32768
/// since APIPE-34). Build ids and cache keys hash it.
pub const FINGERPRINT: &str =
    "libopus 1.6.1; float scalar; eam-opus 1; params 1; resample eam-sinc 1 (N256 P1024 BH4 fc0.95); pcm16 scale 32768";

/// The libopus this build linked.
#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
pub fn libopus_version() -> &'static str {
    opus::version()
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CodecError(pub String);

pub(crate) fn bad(why: impl Into<String>) -> CodecError {
    CodecError(why.into())
}

/// How media is encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediaCodec {
    /// 16-bit PCM.
    Pcm16,
    /// IMA ADPCM, 4 bits a sample, in blocks of [`ADPCM_BLOCK_FRAMES`].
    ImaAdpcm,
    /// Opus, 20 ms packets at 48 kHz with a seek index (APIPE-08).
    Opus,
}

impl MediaCodec {
    pub fn id(self) -> u8 {
        match self {
            MediaCodec::Pcm16 => 0,
            MediaCodec::ImaAdpcm => 1,
            MediaCodec::Opus => 2,
        }
    }

    pub fn from_id(id: u8) -> Option<Self> {
        match id {
            0 => Some(MediaCodec::Pcm16),
            1 => Some(MediaCodec::ImaAdpcm),
            2 => Some(MediaCodec::Opus),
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

/// Reads and checks encoded media's header, including that the data is all there. Opus media
/// is checked whole (its extension, seek index and every packet length) before anything is
/// allocated by the sizes it declares.
pub fn media_format(bytes: &[u8]) -> Result<StreamFormat, CodecError> {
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
    if !(MIN_SOURCE_RATE..=MAX_SOURCE_RATE).contains(&sample_rate) {
        return Err(bad(format!(
            "the sample rate {sample_rate} Hz is outside 8 to 192 kHz"
        )));
    }
    let format = StreamFormat {
        codec,
        channels,
        sample_rate,
        frames,
    };
    if codec == MediaCodec::Opus {
        if bytes[6..8] != [0, 0] {
            return Err(bad("reserved header bytes are set"));
        }
        OpusInfo::parse(bytes)?;
        return Ok(format);
    }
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
        MediaCodec::Opus => None,
    }
}

pub(crate) fn header(codec: MediaCodec, channels: usize, sample_rate: u32, frames: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_BYTES);
    out.extend(MAGIC);
    out.push(codec.id());
    out.push(channels as u8);
    out.extend([0, 0]);
    out.extend(sample_rate.to_le_bytes());
    out.extend(frames.to_le_bytes());
    out
}

/// The first sample that is NaN or infinite, as `(frame, channel, value)`. A source holding one is
/// corrupt, so every encode refuses it rather than writing silence (APIPE-34, item 7).
pub fn first_non_finite(samples: &[f32], channels: usize) -> Option<(usize, usize, f32)> {
    let channels = channels.max(1);
    samples
        .iter()
        .position(|s| !s.is_finite())
        .map(|at| (at / channels, at % channels, samples[at]))
}

/// [`first_non_finite`] as the error every encode gives.
pub fn refuse_non_finite(samples: &[f32], channels: usize) -> Result<(), CodecError> {
    match first_non_finite(samples, channels) {
        Some((frame, channel, value)) => Err(bad(format!(
            "sample {frame} of channel {channel} is {value}; the source is corrupt"
        ))),
        None => Ok(()),
    }
}

/// Encodes interleaved samples (1 or 2 channels) as PCM16 or IMA ADPCM. Opus takes its settings
/// through `encode_opus` (the `encode` feature).
pub fn encode_media(
    codec: MediaCodec,
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
) -> Result<Vec<u8>, CodecError> {
    if !(1..=2).contains(&channels) || sample_rate == 0 {
        return Err(bad("media must have 1 or 2 channels and a sample rate"));
    }
    if !(MIN_SOURCE_RATE..=MAX_SOURCE_RATE).contains(&sample_rate) {
        return Err(bad(format!(
            "the sample rate {sample_rate} Hz is outside 8 to 192 kHz"
        )));
    }
    let frames = samples.len() / channels;
    let samples = &samples[..frames * channels];
    refuse_non_finite(samples, channels)?;
    let mut out = header(codec, channels, sample_rate, frames as u64);
    out.reserve(samples.len() * 2);
    match codec {
        MediaCodec::Pcm16 => {
            for s in samples {
                out.extend(to_i16(*s).to_le_bytes());
            }
        }
        MediaCodec::ImaAdpcm => adpcm::encode_adpcm(samples, channels, &mut out),
        MediaCodec::Opus => return Err(bad("Opus media is encoded with encode_opus")),
    }
    Ok(out)
}

/// PCM16 full scale: 1.0 is 32768, as in a 16-bit WAV, so a WAV's samples go through the cook
/// exactly (APIPE-34, item 11). +1.0 itself clamps to 32767.
pub const PCM16_SCALE: f32 = 32768.0;

pub(crate) fn to_i16(s: f32) -> i16 {
    let s = if s.is_finite() { s } else { 0.0 };
    (s * PCM16_SCALE).round().clamp(-32768.0, 32767.0) as i16
}

/// Decodes all of encoded media to interleaved f32, at the media's own rate. Media of more than
/// [`MAX_WHOLE_DECODE_SAMPLES`] is refused (stream it instead), and Opus output grows as its
/// packets decode rather than by the length the header declares (AUD-17).
pub fn decode_media(bytes: &[u8]) -> Result<(Vec<f32>, StreamFormat), CodecError> {
    let format = media_format(bytes)?;
    let total = usize::try_from(format.frames)
        .ok()
        .and_then(|f| f.checked_mul(format.channels))
        .filter(|&n| n <= MAX_WHOLE_DECODE_SAMPLES)
        .ok_or_else(|| bad("media too long to decode at once; stream it"))?;
    let data = media_data(bytes);
    let out = match format.codec {
        MediaCodec::Pcm16 => data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|s| f32::from(i16::from_le_bytes(*s)) / PCM16_SCALE)
            .collect(),
        MediaCodec::ImaAdpcm => {
            let mut out = vec![0.0; total];
            let mut block = vec![0.0; ADPCM_BLOCK_FRAMES * format.channels];
            for (index, chunk) in out
                .chunks_mut(ADPCM_BLOCK_FRAMES * format.channels)
                .enumerate()
            {
                let n =
                    decode_adpcm_block(data, format.channels, format.frames, index, &mut block)?;
                chunk.copy_from_slice(&block[..n * format.channels]);
            }
            out
        }
        MediaCodec::Opus => {
            let mut stream = OpusStream::open(std::sync::Arc::from(bytes))?;
            // A packet can be 3 bytes for 960 frames, so the declared length is not reserved up
            // front: the output grows by what decodes, a second of packets at a time, its
            // capacity doubling but never past `total`, so no allocation is over `total`.
            let step = opus_media::FRAME_SAMPLES
                * usize::from(opus_media::SEEK_INTERVAL)
                * format.channels;
            let mut out: Vec<f32> = Vec::new();
            let mut buf = vec![0.0; step.min(total)];
            while out.len() < total {
                let room = (total - out.len()).min(buf.len());
                match stream.decode(&mut buf[..room])? {
                    0 => return Err(bad("Opus media ended early")),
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
            out
        }
    };
    Ok((out, format))
}

/// The data after the header.
pub fn media_data(bytes: &[u8]) -> &[u8] {
    &bytes[HEADER_BYTES.min(bytes.len())..]
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
#[cfg(all(test, target_arch = "wasm32"))]
mod web_tests;
