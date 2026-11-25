//! Opus encode and the cook's 48 kHz resampler (the `encode` feature; APIPE-08 decision record
//! sections 9.4, 9.5 and 10.3). Every encoder parameter is set here explicitly; changing one
//! changes [`crate::FINGERPRINT`].

use opus::{Application, Bandwidth, Bitrate, Channels, Encoder, FrameSize, Signal};

use crate::opus_media::{
    FLAG_LOOP_ENTRY, FRAME_SAMPLES, MAX_PACKET_BYTES, OPUS_RATE, SEEK_INTERVAL,
};
use crate::{bad, header, CodecError, MediaCodec, OPUS_EXTENSION_BYTES};

/// What the encoder tunes for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpusSignal {
    /// Music, ambiences and effects.
    Music,
    /// Dialogue.
    Voice,
}

/// The per-asset part of the encoder parameters. The cook (`euc_asset_pipeline::audio_cook`)
/// sends sounds of at least `snd.opus_min_ms`, and music, dialogue and ambiences, to Opus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpusEncodeSettings {
    /// The asset's own bitrate, else its category's: `snd.opus_music_kbps`,
    /// `snd.opus_ambience_kbps`, `snd.opus_dialogue_kbps` (mono) or `snd.opus_sfx_kbps`.
    pub kbps: u16,
    pub signal: OpusSignal,
    /// The source's bit depth: 16, or 24 for 24-bit and float sources.
    pub lsb_depth: u8,
}

fn opus_error(err: opus::Error) -> CodecError {
    bad(format!("Opus encoder: {}", err.description()))
}

/// Encodes interleaved 48 kHz samples (1 or 2 channels) as Opus media. With a loop start, the
/// tail is filled with the loop body and the packets around the loop entry are coded without
/// prediction, so a seek to the loop start decodes as linear playback does.
pub fn encode_opus(
    samples: &[f32],
    channels: usize,
    loop_start: Option<u64>,
    settings: OpusEncodeSettings,
) -> Result<Vec<u8>, CodecError> {
    if !(1..=2).contains(&channels) || !samples.len().is_multiple_of(channels) {
        return Err(bad("Opus media must have 1 or 2 channels"));
    }
    let frames = (samples.len() / channels) as u64;
    if frames == 0 {
        return Err(bad("no samples to encode"));
    }
    // libopus would take NaN and infinity; a source holding them is corrupt (APIPE-34, item 7).
    crate::refuse_non_finite(samples, channels)?;
    if loop_start.is_some_and(|l| l >= frames) {
        return Err(bad("the loop starts past the end"));
    }
    let mut encoder = Encoder::new(
        OPUS_RATE,
        if channels == 2 {
            Channels::Stereo
        } else {
            Channels::Mono
        },
        Application::Audio,
    )
    .map_err(opus_error)?;
    encoder
        .set_signal(match settings.signal {
            OpusSignal::Music => Signal::Music,
            OpusSignal::Voice => Signal::Voice,
        })
        .map_err(opus_error)?;
    encoder
        .set_bitrate(Bitrate::Bits(i32::from(settings.kbps) * 1000))
        .map_err(opus_error)?;
    encoder.set_vbr(true).map_err(opus_error)?;
    encoder.set_vbr_constraint(false).map_err(opus_error)?;
    encoder.set_complexity(10).map_err(opus_error)?;
    encoder
        .set_expert_frame_duration(FrameSize::Ms20)
        .map_err(opus_error)?;
    encoder.set_inband_fec(false).map_err(opus_error)?;
    encoder.set_dtx(false).map_err(opus_error)?;
    encoder.set_packet_loss_perc(0).map_err(opus_error)?;
    encoder
        .set_lsb_depth(i32::from(settings.lsb_depth.clamp(8, 24)))
        .map_err(opus_error)?;
    encoder
        .set_max_bandwidth(Bandwidth::Fullband)
        .map_err(opus_error)?;
    encoder
        .set_phase_inversion_disabled(true)
        .map_err(opus_error)?;
    let pre_skip = u16::try_from(encoder.get_lookahead().map_err(opus_error)?)
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(|| bad("the encoder's lookahead is out of range"))?;

    let packet_count = (frames + u64::from(pre_skip)).div_ceil(FRAME_SAMPLES as u64);
    let packet_count32 =
        u32::try_from(packet_count).map_err(|_| bad("too many packets for Opus media"))?;
    // The input runs to the end of the last packet: the source, then the loop body again (or
    // silence for a one-shot), so the last packets code the real continuation.
    let input_frames = packet_count as usize * FRAME_SAMPLES;
    let mut input = Vec::with_capacity(input_frames * channels);
    input.extend_from_slice(samples);
    match loop_start {
        Some(start) => {
            let body = &samples[start as usize * channels..];
            while input.len() < input_frames * channels {
                let n = body.len().min(input_frames * channels - input.len());
                input.extend_from_slice(&body[..n]);
            }
        }
        None => input.resize(input_frames * channels, 0.0),
    }
    let loop_packets = loop_start.map(|start| {
        let p = (start + u64::from(pre_skip)) / FRAME_SAMPLES as u64;
        p.saturating_sub(2)..=p + 1
    });

    let index_count = packet_count.div_ceil(u64::from(SEEK_INTERVAL));
    let mut index = Vec::with_capacity(index_count as usize);
    let mut data = Vec::new();
    let mut packet = [0u8; MAX_PACKET_BYTES];
    let mut predicting = true;
    for p in 0..packet_count {
        if p % u64::from(SEEK_INTERVAL) == 0 {
            index.push(u32::try_from(data.len()).map_err(|_| bad("Opus media is over 4 GiB"))?);
        }
        let no_prediction = loop_packets.as_ref().is_some_and(|r| r.contains(&p));
        if no_prediction == predicting {
            encoder
                .set_prediction_disabled(no_prediction)
                .map_err(opus_error)?;
            predicting = !no_prediction;
        }
        let at = p as usize * FRAME_SAMPLES * channels;
        let len = encoder
            .encode_float(&input[at..at + FRAME_SAMPLES * channels], &mut packet)
            .map_err(opus_error)?;
        if !(1..=MAX_PACKET_BYTES).contains(&len) {
            return Err(bad("the encoder made a packet of a bad length"));
        }
        data.extend((len as u16).to_le_bytes());
        data.extend_from_slice(&packet[..len]);
    }

    let mut out = header(MediaCodec::Opus, channels, OPUS_RATE, frames);
    out.reserve(OPUS_EXTENSION_BYTES + index.len() * 4 + data.len());
    out.extend(pre_skip.to_le_bytes());
    out.extend((FRAME_SAMPLES as u16).to_le_bytes());
    out.extend(SEEK_INTERVAL.to_le_bytes());
    let flags = if loop_start.is_some() {
        FLAG_LOOP_ENTRY
    } else {
        0
    };
    out.extend(flags.to_le_bytes());
    out.extend(packet_count32.to_le_bytes());
    out.extend((index.len() as u32).to_le_bytes());
    out.extend(loop_start.unwrap_or(u64::MAX).to_le_bytes());
    out.extend(0u64.to_le_bytes());
    for offset in index {
        out.extend(offset.to_le_bytes());
    }
    out.extend(data);
    Ok(out)
}

/// Taps of the resampling kernel, counted at the lower of the two rates.
const SINC_TAPS: i64 = 256;
/// Phases in the kernel table.
const SINC_PHASES: i64 = 1024;
pub use crate::{MAX_SOURCE_RATE, MIN_SOURCE_RATE};

/// fdlibm's `__kernel_sin` and `__kernel_cos` coefficients, for |x| <= pi/4, written as
/// published; each literal rounds to the same f64 as fdlibm's.
#[allow(clippy::excessive_precision)]
mod fdlibm {
    pub(super) const S1: f64 = -1.666_666_666_666_663_243_48e-1;
    pub(super) const S2: f64 = 8.333_333_333_322_489_461_24e-3;
    pub(super) const S3: f64 = -1.984_126_982_985_794_931_34e-4;
    pub(super) const S4: f64 = 2.755_731_370_707_006_767_89e-6;
    pub(super) const S5: f64 = -2.505_076_025_340_686_341_95e-8;
    pub(super) const S6: f64 = 1.589_690_995_211_550_102_21e-10;
    pub(super) const C1: f64 = 4.166_666_666_666_660_190_37e-2;
    pub(super) const C2: f64 = -1.388_888_888_887_410_957_49e-3;
    pub(super) const C3: f64 = 2.480_158_728_947_672_941_78e-5;
    pub(super) const C4: f64 = -2.755_731_435_139_066_330_35e-7;
    pub(super) const C5: f64 = 2.087_572_321_298_174_827_90e-9;
    pub(super) const C6: f64 = -1.135_964_755_778_819_482_65e-11;
}

use fdlibm::{C1, C2, C3, C4, C5, C6, S1, S2, S3, S4, S5, S6};

fn kernel_sin(x: f64) -> f64 {
    let z = x * x;
    let r = S2 + z * (S3 + z * (S4 + z * (S5 + z * S6)));
    x + z * x * (S1 + z * r)
}

fn kernel_cos(x: f64) -> f64 {
    let z = x * x;
    let r = z * (C1 + z * (C2 + z * (C3 + z * (C4 + z * (C5 + z * C6)))));
    let hz = 0.5 * z;
    let w = 1.0 - hz;
    w + (((1.0 - w) - hz) + z * r)
}

/// sin(pi num / den) from basic IEEE operations only: the reduction is exact in integers and
/// the polynomials are fixed, so every host and architecture gives the same bits. Platform
/// `sin` does not (Addendum A of the APIPE-08 decision record).
pub(crate) fn sin_pi(num: i64, den: i64) -> f64 {
    debug_assert!(den > 0 && den < 1 << 50);
    // Work in quarter turns of 4 den, so every fold stays an integer.
    let (num, den) = (num.rem_euclid(2 * den), den);
    let (n, sign) = if num >= den {
        (num - den, -1.0)
    } else {
        (num, 1.0)
    };
    // n / den is in [0, 1): fold to [0, 1/2], then use cos past 1/4.
    let n = if 2 * n > den { den - n } else { n };
    let value = if 4 * n > den {
        kernel_cos(std::f64::consts::PI * (den - 2 * n) as f64 / (2 * den) as f64)
    } else {
        kernel_sin(std::f64::consts::PI * n as f64 / den as f64)
    };
    sign * value
}

/// cos(pi num / den), as [`sin_pi`].
pub(crate) fn cos_pi(num: i64, den: i64) -> f64 {
    sin_pi(2 * num + den, 2 * den)
}

/// The resampling kernel table for a source rate: `(SINC_PHASES + 1)` phases of `taps` weights,
/// phase-major. Phase `k`, tap `j` weighs the input sample `j - taps/2 + 1` samples from the
/// output position's whole part, at `k / SINC_PHASES` past it. The kernel is
/// `2 fc sinc(2 fc t) w(t)` with `fc` 0.475 cycles and `t` in samples of the lower rate, under a
/// 4-term Blackman-Harris window 256 lower-rate samples wide; each phase is scaled to unit gain
/// at DC by its own sum, taken in tap order.
/// A resampling kernel: the phase table and its taps.
pub(crate) type Kernel = (Vec<f64>, usize);

/// The resampling kernel for `source_rate`, built once per rate per process and shared after
/// (APIPE-34, item 4); a cook resamples every sound at one of a handful of rates.
pub(crate) fn kernel_table(source_rate: u32) -> std::sync::Arc<Kernel> {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static TABLES: OnceLock<Mutex<BTreeMap<u32, Arc<Kernel>>>> = OnceLock::new();
    let tables = TABLES.get_or_init(Default::default);
    if let Some(table) = tables
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&source_rate)
    {
        return Arc::clone(table);
    }
    // Built outside the lock; two threads that race build the same table, and one is kept.
    let built = Arc::new(build_kernel_table(source_rate));
    Arc::clone(
        tables
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(source_rate)
            .or_insert(built),
    )
}

fn build_kernel_table(source_rate: u32) -> (Vec<f64>, usize) {
    let (scale_num, scale_den) = lower_rate_scale(source_rate);
    let taps = taps_for(source_rate);
    let centre = taps as i64 / 2 - 1;
    let mut table = Vec::with_capacity((SINC_PHASES as usize + 1) * taps);
    for k in 0..=SINC_PHASES {
        let start = table.len();
        for j in 0..taps as i64 {
            // The distance in input samples is (P (j - centre) - k) / P; in lower-rate samples
            // it is that times scale_num / scale_den.
            let num = (SINC_PHASES * (j - centre) - k) * scale_num;
            let den = SINC_PHASES * scale_den;
            if 2 * num.abs() >= SINC_TAPS * den {
                table.push(0.0);
                continue;
            }
            // sinc(0.95 t) in half turns of 19 num / (20 den), without the pi t divisor
            // until the end.
            let sinc = if num == 0 {
                0.95
            } else {
                sin_pi(19 * num, 20 * den) / (std::f64::consts::PI * num as f64 / den as f64)
            };
            // Window arguments: m t / 128 half turns.
            let window = 0.35875
                + 0.48829 * cos_pi(num, 128 * den)
                + 0.14128 * cos_pi(2 * num, 128 * den)
                + 0.01168 * cos_pi(3 * num, 128 * den);
            table.push(sinc * window);
        }
        let sum: f64 = table[start..].iter().sum();
        for weight in &mut table[start..] {
            *weight /= sum;
        }
    }
    (table, taps)
}

/// The ratio that turns input samples into lower-rate samples, reduced.
fn lower_rate_scale(source_rate: u32) -> (i64, i64) {
    if source_rate <= OPUS_RATE {
        return (1, 1);
    }
    let (a, b) = (i64::from(OPUS_RATE), i64::from(source_rate));
    let g = gcd(a, b);
    (a / g, b / g)
}

/// Input taps: 256 lower-rate samples, so more when downsampling.
fn taps_for(source_rate: u32) -> usize {
    if source_rate <= OPUS_RATE {
        return SINC_TAPS as usize;
    }
    let taps = (SINC_TAPS as u64 * u64::from(source_rate)).div_ceil(u64::from(OPUS_RATE));
    (taps + taps % 2) as usize
}

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Resamples interleaved samples to 48 kHz with a fixed scalar windowed-sinc filter, so every
/// host gives the same floats; 48 kHz passes through unchanged. A one-shot has
/// `round(frames x 48000 / rate)` frames and reads zeros outside its samples. A looped sound
/// keeps its intro at that ratio, `round(loop_start x 48000 / rate)` frames, and its body is
/// made exactly periodic: `round(body x 48000 / rate)` frames, mapped through the exact ratio
/// of the two body lengths, with taps wrapping within the body, so the seam is continuous.
pub fn resample_to_48k(
    samples: &[f32],
    channels: usize,
    rate: u32,
    loop_start: Option<u64>,
) -> Result<(Vec<f32>, Option<u64>), CodecError> {
    if !(1..=2).contains(&channels) || !samples.len().is_multiple_of(channels) {
        return Err(bad("resampling needs 1 or 2 channels"));
    }
    if !(MIN_SOURCE_RATE..=MAX_SOURCE_RATE).contains(&rate) {
        return Err(bad("source rates run from 8 to 192 kHz"));
    }
    let frames = (samples.len() / channels) as u64;
    if loop_start.is_some_and(|l| l >= frames) {
        return Err(bad("the loop starts past the end"));
    }
    if rate == OPUS_RATE {
        return Ok((samples.to_vec(), loop_start));
    }
    let src = u64::from(rate);
    let dst = u64::from(OPUS_RATE);
    let map = |n: u64| (n * dst + src / 2) / src;
    let kernel = kernel_table(rate);
    let (table, taps) = (&kernel.0, kernel.1);
    let centre = taps as i64 / 2 - 1;
    let len = frames as i64;
    let body = loop_start.map(|l| (l as i64, len - l as i64));
    let (intro_out, body_out) = match loop_start {
        Some(l) => (map(l), map(frames - l).max(1)),
        None => (map(frames), 0),
    };

    let mut out = Vec::with_capacity((intro_out + body_out) as usize * channels);
    let mut acc = [0.0f64; 2];
    // One output frame from the whole input sample `base`, `num / den` past it; `read` maps
    // an input index to the sample it reads, or None for silence.
    let mut emit = |base: i64, num: u64, den: u64, read: &dyn Fn(i64) -> Option<i64>| {
        let u = (num as f64 / den as f64) * SINC_PHASES as f64;
        let phase = (u as usize).min(SINC_PHASES as usize - 1);
        let f = u - phase as f64;
        let a = &table[phase * taps..(phase + 1) * taps];
        let b = &table[(phase + 1) * taps..(phase + 2) * taps];
        acc[..channels].fill(0.0);
        for j in 0..taps {
            let Some(k) = read(base + j as i64 - centre) else {
                continue;
            };
            let c = a[j] * (1.0 - f) + b[j] * f;
            for (ch, sum) in acc[..channels].iter_mut().enumerate() {
                *sum += c * f64::from(samples[k as usize * channels + ch]);
            }
        }
        out.extend(acc[..channels].iter().map(|s| *s as f32));
    };
    // The intro (or the whole one-shot): input positions at the plain ratio.
    let linear = |k: i64| match body {
        _ if k < 0 => None,
        Some((start, length)) if k >= len => Some(start + (k - start).rem_euclid(length)),
        _ if k >= len => None,
        _ => Some(k),
    };
    for n in 0..intro_out {
        let num = n * src;
        emit((num / dst) as i64, num % dst, dst, &linear);
    }
    // The body: output m sits at loop_start + m x body / body_out, and taps wrap in the body.
    if let Some((start, length)) = body {
        let wrap = |k: i64| Some(start + (k - start).rem_euclid(length));
        for m in 0..body_out {
            let num = m * length as u64;
            emit(
                start + (num / body_out) as i64,
                num % body_out,
                body_out,
                &wrap,
            );
        }
    }
    Ok((out, loop_start.map(|_| intro_out)))
}

/// Inputs per function in [`host_math_fingerprint`].
const HOST_MATH_INPUTS: u32 = 65_536;

/// A blake3 of this host's `acos`, `cos`, `exp`, `ln`, `log10` and `powf` over fixed inputs:
/// the platform maths libopus calls. Hosts with the same target triple can differ in it (a
/// glibc version, its FMA code paths, another C runtime), and then libopus may encode other
/// bytes, so the audio cook keys on it beside the triple (APIPE-08 decision, Addendum A.4).
pub fn host_math_fingerprint() -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    let mut feed = |value: f64| {
        hasher.update(&value.to_bits().to_le_bytes());
    };
    for i in 0..HOST_MATH_INPUTS {
        // Spread over each function's interesting range, with the ends included.
        let unit = f64::from(i) / f64::from(HOST_MATH_INPUTS - 1);
        feed((unit * 2.0 - 1.0).acos());
        feed((unit * 400.0 - 200.0).cos());
        feed((unit * 80.0 - 40.0).exp());
        let positive = 1e-6 + unit * 1e4;
        feed(positive.ln());
        feed(positive.log10());
        feed((1e-3 + unit * 50.0).powf(unit * 8.0 - 4.0));
    }
    *hasher.finalize().as_bytes()
}
