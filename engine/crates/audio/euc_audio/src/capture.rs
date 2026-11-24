//! `audio.capture`: records the mix to a WAV file in headless runs.
//!
//! [`capture`] renders the next frames of a headless [`AudioEngine`] on the calling thread, the
//! same mix the device would play, so it never runs on (or waits for) the real-time thread. The
//! file is 16-bit PCM at the engine's rate and channel count.

use crate::{AudioEngine, AudioError};

/// Most frames one capture renders: a minute at 48 kHz.
pub const MAX_CAPTURE_FRAMES: usize = 48_000 * 60;

/// A captured mix: the float samples and the WAV bytes they encode to.
#[derive(Clone, Debug, PartialEq)]
pub struct Capture {
    pub sample_rate: u32,
    pub channels: usize,
    /// Interleaved samples as mixed.
    pub samples: Vec<f32>,
    /// A RIFF WAV of `samples`, 16-bit PCM.
    pub wav: Vec<u8>,
    /// Largest absolute sample.
    pub peak: f32,
}

/// Renders `frames` frames of `engine` and encodes them. Fails with more than
/// [`MAX_CAPTURE_FRAMES`].
pub fn capture(engine: &mut AudioEngine, frames: usize) -> Result<Capture, AudioError> {
    if frames > MAX_CAPTURE_FRAMES {
        return Err(AudioError::Config(format!(
            "capture of {frames} frames is more than {MAX_CAPTURE_FRAMES}"
        )));
    }
    let channels = engine.channels();
    let sample_rate = engine.config().sample_rate;
    let mut samples = vec![0.0; frames * channels];
    engine.mix_into(&mut samples)?;
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let wav = encode_wav16(&samples, channels, sample_rate);
    Ok(Capture {
        sample_rate,
        channels,
        samples,
        wav,
        peak,
    })
}

/// A RIFF WAV of interleaved samples as 16-bit PCM, clipped to -1..1.
pub fn encode_wav16(samples: &[f32], channels: usize, sample_rate: u32) -> Vec<u8> {
    let channels = channels.max(1) as u16;
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * u32::from(channels) * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let s = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        out.extend_from_slice(&((s * 32767.0).round() as i16).to_le_bytes());
    }
    out
}

/// How two mixes differ: the result of a golden compare (`audio_golden_compare`).
#[derive(Clone, Debug, PartialEq)]
pub struct PcmDiff {
    /// Same rate, channels and length, and every sample equal.
    pub identical: bool,
    /// Whether the two have the same rate, channel count and number of frames. When they do not,
    /// the sample figures cover only the frames both have.
    pub same_format: bool,
    /// Frames compared: the shorter of the two.
    pub frames_compared: usize,
    /// Samples that differ, over every channel.
    pub differing_samples: usize,
    /// The first frame with a difference.
    pub first_difference_frame: Option<usize>,
    /// Largest absolute sample difference, linear (full scale is 1.0).
    pub peak_error: f32,
    /// RMS of the difference, linear.
    pub rms_error: f32,
}

impl PcmDiff {
    /// `peak_error` in dB relative to full scale; `None` when there is no difference.
    pub fn peak_error_db(&self) -> Option<f32> {
        to_db(self.peak_error)
    }

    /// `rms_error` in dB relative to full scale; `None` when there is no difference.
    pub fn rms_error_db(&self) -> Option<f32> {
        to_db(self.rms_error)
    }
}

fn to_db(linear: f32) -> Option<f32> {
    (linear > 0.0).then(|| 20.0 * linear.log10())
}

/// One interleaved PCM stream for [`compare_pcm`].
#[derive(Clone, Copy, Debug)]
pub struct Pcm<'a> {
    pub samples: &'a [f32],
    pub channels: usize,
    pub sample_rate: u32,
}

/// Compares a mix against its golden, sample by sample. Deterministic: the sums run in sample
/// order in `f64`. Bit-compare is only meaningful on one platform; across platforms read
/// `peak_error_db` against a tolerance.
pub fn compare_pcm(mix: Pcm<'_>, golden: Pcm<'_>) -> PcmDiff {
    let channels = mix.channels.max(1);
    let mix_frames = mix.samples.len() / channels;
    let golden_frames = golden.samples.len() / golden.channels.max(1);
    let same_format = mix.channels == golden.channels
        && mix.sample_rate == golden.sample_rate
        && mix_frames == golden_frames
        && mix.samples.len() == golden.samples.len();
    let frames = if mix.channels == golden.channels {
        mix_frames.min(golden_frames)
    } else {
        0
    };
    let mut differing = 0usize;
    let mut first = None;
    let mut peak = 0.0f32;
    let mut sum = 0.0f64;
    for i in 0..frames * channels {
        let (a, b) = (mix.samples[i], golden.samples[i]);
        if a.to_bits() != b.to_bits() {
            differing += 1;
            first.get_or_insert(i / channels);
            let d = (a - b).abs();
            let d = if d.is_finite() { d } else { f32::MAX };
            peak = peak.max(d);
            sum += f64::from(d) * f64::from(d);
        }
    }
    let count = frames * channels;
    let rms = if count == 0 {
        0.0
    } else {
        (sum / count as f64).sqrt() as f32
    };
    PcmDiff {
        identical: same_format && differing == 0,
        same_format,
        frames_compared: frames,
        differing_samples: differing,
        first_difference_frame: first,
        peak_error: peak,
        rms_error: rms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioConfig, SoundBank, SoundEvent, SoundEventId, BANK_VERSION};

    fn setup(engine: &mut AudioEngine) {
        let tone: Vec<f32> = (0..4800).map(|i| 0.4 * (i as f32 * 0.05).sin()).collect();
        engine.load_media("tone", &tone, 1, 48_000).unwrap();
        let bank = SoundBank {
            version: BANK_VERSION,
            name: "capture".into(),
            events: vec![SoundEvent::simple("beep", "tone", "sfx")],
        };
        engine.load_bank(&bank).unwrap();
        engine.post(SoundEventId::from_name("beep"), None, &[]);
    }

    #[test]
    fn capture_matches_offline_golden() {
        let mut engine = AudioEngine::new(AudioConfig::default()).unwrap();
        setup(&mut engine);
        let captured = capture(&mut engine, 2048).unwrap();
        // The golden: the same mix rendered offline through a split renderer.
        let (mut offline, mut renderer) =
            AudioEngine::with_renderer(AudioConfig::default()).unwrap();
        setup(&mut offline);
        offline.update();
        let mut golden = vec![0.0; 2048 * offline.channels()];
        renderer.process(&mut golden);
        assert_eq!(captured.samples, golden);
        assert!(
            captured.peak > 0.1,
            "the tone is audible: {}",
            captured.peak
        );
        // The WAV is a 44-byte header and the samples as 16-bit PCM.
        let wav = &captured.wav;
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(
            u16::from_le_bytes([wav[22], wav[23]]) as usize,
            captured.channels
        );
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 48_000);
        assert_eq!(wav.len(), 44 + golden.len() * 2);
        for (i, s) in golden.iter().enumerate() {
            let pcm = i16::from_le_bytes([wav[44 + 2 * i], wav[45 + 2 * i]]);
            assert!((f32::from(pcm) / 32767.0 - s).abs() <= 1.0 / 32767.0);
        }
        assert!(capture(&mut engine, MAX_CAPTURE_FRAMES + 1).is_err());
    }

    #[test]
    fn compare_pcm_reports_differences() {
        let golden: Vec<f32> = (0..96).map(|i| 0.25 * (i as f32 * 0.1).sin()).collect();
        fn pcm(samples: &[f32]) -> Pcm<'_> {
            Pcm {
                samples,
                channels: 2,
                sample_rate: 48_000,
            }
        }
        let same = compare_pcm(pcm(&golden), pcm(&golden));
        assert!(same.identical && same.same_format);
        assert_eq!((same.differing_samples, same.peak_error_db()), (0, None));
        assert_eq!(same.frames_compared, 48);

        let mut changed = golden.clone();
        changed[21] += 0.001;
        changed[40] -= 0.01;
        let diff = compare_pcm(pcm(&changed), pcm(&golden));
        assert!(!diff.identical && diff.same_format);
        assert_eq!(diff.differing_samples, 2);
        assert_eq!(diff.first_difference_frame, Some(10));
        assert!((diff.peak_error - 0.01).abs() < 1e-6, "{diff:?}");
        assert!((diff.peak_error_db().unwrap() + 40.0).abs() < 0.01);

        let short = compare_pcm(pcm(&golden[..64]), pcm(&golden));
        assert!(!short.identical && !short.same_format);
        assert_eq!((short.frames_compared, short.differing_samples), (32, 0));
        let mono = Pcm {
            samples: &golden,
            channels: 1,
            sample_rate: 48_000,
        };
        let other = compare_pcm(mono, pcm(&golden));
        assert!(!other.same_format);
        assert_eq!(other.frames_compared, 0);
    }
}
