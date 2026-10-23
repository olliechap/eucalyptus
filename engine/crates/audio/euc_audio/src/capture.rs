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
}
