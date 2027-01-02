//! Live speech (AUD-09, `voice` feature): one talker's 20 ms Opus packets at 48 kHz mono, made
//! and decoded as they come. A browser build has neither end: libopus cannot build there.

use opus::{Application, Bitrate, Channels, Decoder, Encoder, FrameSize, Signal};

use crate::{is_voice_packet, CodecError, MAX_VOICE_PACKET_BYTES, OPUS_RATE, VOICE_FRAME};

/// How a [`VoiceEncoder`] encodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceEncodeSettings {
    /// Clamped to 6,000 to 64,000.
    pub bits_per_s: u32,
    /// Packets expected lost, in percent: above 0 each packet also carries a rough copy of the
    /// one before it, which [`VoiceDecoder::recover`] plays when that one is lost. libopus makes
    /// no copy below about 10 at the usual bitrates.
    pub loss_percent: u8,
}

impl Default for VoiceEncodeSettings {
    fn default() -> Self {
        Self {
            bits_per_s: 24_000,
            loss_percent: 10,
        }
    }
}

fn opus_error(err: opus::Error) -> CodecError {
    CodecError(format!("voice: {}", err.description()))
}

/// Encodes one talker's microphone.
pub struct VoiceEncoder {
    encoder: Encoder,
}

impl VoiceEncoder {
    pub fn new(settings: VoiceEncodeSettings) -> Result<Self, CodecError> {
        let mut encoder =
            Encoder::new(OPUS_RATE, Channels::Mono, Application::Voip).map_err(opus_error)?;
        let bits = settings.bits_per_s.clamp(6_000, 64_000) as i32;
        let loss = i32::from(settings.loss_percent.min(100));
        encoder
            .set_signal(Signal::Voice)
            .and_then(|()| encoder.set_bitrate(Bitrate::Bits(bits)))
            .and_then(|()| encoder.set_vbr(true))
            .and_then(|()| encoder.set_vbr_constraint(true))
            .and_then(|()| encoder.set_complexity(5))
            .and_then(|()| encoder.set_expert_frame_duration(FrameSize::Ms20))
            .and_then(|()| encoder.set_inband_fec(loss > 0))
            .and_then(|()| encoder.set_packet_loss_perc(loss))
            .and_then(|()| encoder.set_dtx(true))
            .map_err(opus_error)?;
        Ok(Self { encoder })
    }

    /// Encodes `pcm` into `out`, which it clears first. `out` stays empty when nobody has been
    /// speaking for a while: nothing need be sent. A sample that is no number counts as silence.
    pub fn encode(
        &mut self,
        pcm: &[f32; VOICE_FRAME],
        out: &mut Vec<u8>,
    ) -> Result<(), CodecError> {
        out.clear();
        let mut clean = *pcm;
        for s in &mut clean {
            *s = if s.is_finite() {
                s.clamp(-1.0, 1.0)
            } else {
                0.0
            };
        }
        out.resize(MAX_VOICE_PACKET_BYTES, 0);
        let bytes = self.encoder.encode_float(&clean, out).map_err(opus_error)?;
        // libopus says "send nothing" with a packet of 2 bytes or fewer.
        out.truncate(if bytes <= 2 { 0 } else { bytes });
        Ok(())
    }

    /// The next frame starts a new sentence: nothing of the last one is mixed into it.
    pub fn reset(&mut self) -> Result<(), CodecError> {
        self.encoder.reset_state().map_err(opus_error)
    }
}

/// Decodes one talker's packets in order. The packets come from other players: anything
/// that is not a voice packet is refused before libopus sees it.
pub struct VoiceDecoder {
    decoder: Decoder,
}

impl VoiceDecoder {
    pub fn new() -> Result<Self, CodecError> {
        Ok(Self {
            decoder: Decoder::new(OPUS_RATE, Channels::Mono).map_err(opus_error)?,
        })
    }

    fn run(
        &mut self,
        packet: &[u8],
        out: &mut [f32; VOICE_FRAME],
        recover: bool,
    ) -> Result<(), CodecError> {
        let frames = self.decoder.decode_float(packet, out, recover);
        // A packet can be made that decodes to millions of times full scale.
        for s in out.iter_mut() {
            *s = if s.is_finite() {
                s.clamp(-1.0, 1.0)
            } else {
                0.0
            };
        }
        match frames.map_err(opus_error)? {
            VOICE_FRAME => Ok(()),
            n => Err(CodecError(format!("voice: a packet of {n} samples"))),
        }
    }

    fn checked<'a>(&self, packet: &'a [u8]) -> Result<&'a [u8], CodecError> {
        if is_voice_packet(packet) {
            Ok(packet)
        } else {
            Err(CodecError("voice: not a 20 ms mono packet".into()))
        }
    }

    /// The next packet.
    pub fn decode(
        &mut self,
        packet: &[u8],
        out: &mut [f32; VOICE_FRAME],
    ) -> Result<(), CodecError> {
        let packet = self.checked(packet)?;
        self.run(packet, out, false)
    }

    /// The packet before `next` was lost: plays the copy `next` carries of it, or a guess from
    /// what came before when it carries none. Decode `next` itself after this.
    pub fn recover(&mut self, next: &[u8], out: &mut [f32; VOICE_FRAME]) -> Result<(), CodecError> {
        let next = self.checked(next)?;
        self.run(next, out, true)
    }

    /// A packet was lost and the one after it has not come: a guess from what came before,
    /// which fades out over a few calls in a row.
    pub fn conceal(&mut self, out: &mut [f32; VOICE_FRAME]) -> Result<(), CodecError> {
        self.run(&[], out, false)
    }

    /// The next packet starts a new sentence.
    pub fn reset(&mut self) -> Result<(), CodecError> {
        self.decoder.reset_state().map_err(opus_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A buzz near a voice's pitch, louder and quieter five times a second.
    fn speech(frame: usize) -> [f32; VOICE_FRAME] {
        std::array::from_fn(|i| {
            let t = (frame * VOICE_FRAME + i) as f32 / 48_000.0;
            let buzz: f32 = (1..8)
                .map(|h| (t * 140.0 * h as f32 * std::f32::consts::TAU).sin() / h as f32)
                .sum();
            0.2 * buzz * (0.6 + 0.4 * (t * 5.0 * std::f32::consts::TAU).sin())
        })
    }

    fn rms(pcm: &[f32]) -> f32 {
        (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len() as f32).sqrt()
    }

    #[test]
    fn speech_comes_out_as_loud_as_it_went_in_and_fits_its_bitrate() {
        let mut encoder = VoiceEncoder::new(VoiceEncodeSettings::default()).unwrap();
        let mut decoder = VoiceDecoder::new().unwrap();
        let (mut packet, mut pcm) = (Vec::new(), [0.0; VOICE_FRAME]);
        let (mut bytes, mut heard, mut said) = (0, 0.0, 0.0);
        for frame in 0..100 {
            let spoken = speech(frame);
            encoder.encode(&spoken, &mut packet).unwrap();
            assert!(is_voice_packet(&packet), "{packet:?}");
            bytes += packet.len();
            decoder.decode(&packet, &mut pcm).unwrap();
            if frame > 5 {
                heard += rms(&pcm);
                said += rms(&spoken);
            }
        }
        assert!((heard / said - 1.0).abs() < 0.2, "{heard} for {said}");
        let kbps = bytes as f32 * 8.0 / 2_000.0;
        assert!((12.0..=27.0).contains(&kbps), "{kbps} kbit/s");
    }

    #[test]
    fn silence_stops_the_sending_and_speech_starts_it() {
        let mut encoder = VoiceEncoder::new(VoiceEncodeSettings::default()).unwrap();
        let mut packet = Vec::new();
        for frame in 0..10 {
            encoder.encode(&speech(frame), &mut packet).unwrap();
        }
        let mut sent = 0;
        for _ in 0..100 {
            encoder.encode(&[0.0; VOICE_FRAME], &mut packet).unwrap();
            sent += usize::from(!packet.is_empty());
        }
        assert!(sent < 30, "{sent} packets of silence");
        encoder.encode(&speech(0), &mut packet).unwrap();
        assert!(!packet.is_empty());
    }

    #[test]
    fn a_lost_packet_is_recovered_from_the_next() {
        let mut encoder = VoiceEncoder::new(VoiceEncodeSettings::default()).unwrap();
        let mut decoder = VoiceDecoder::new().unwrap();
        let mut packets = vec![Vec::new(); 30];
        for (frame, packet) in packets.iter_mut().enumerate() {
            encoder.encode(&speech(frame), packet).unwrap();
        }
        let mut pcm = [0.0; VOICE_FRAME];
        for packet in &packets[..20] {
            decoder.decode(packet, &mut pcm).unwrap();
        }
        // The copies themselves: a decoder that heard nothing before has nothing to guess from.
        let copied = packets.iter().filter(|packet| {
            let mut copy = [0.0; VOICE_FRAME];
            let mut other = VoiceDecoder::new().unwrap();
            other.recover(packet, &mut copy).unwrap();
            rms(&copy) > 0.02
        });
        assert!(copied.count() > 5, "the packets carry no copies");
        decoder.recover(&packets[21], &mut pcm).unwrap();
        assert!(rms(&pcm) > 0.3 * rms(&speech(20)), "{}", rms(&pcm));
        decoder.decode(&packets[21], &mut pcm).unwrap();
        // With nothing more, the guesses fade.
        for _ in 0..25 {
            decoder.conceal(&mut pcm).unwrap();
        }
        assert!(rms(&pcm) < 0.02, "{}", rms(&pcm));
    }

    #[test]
    fn a_strangers_bytes_are_refused_or_decoded_but_never_more_than_a_frame() {
        let mut decoder = VoiceDecoder::new().unwrap();
        let mut pcm = [0.0; VOICE_FRAME];
        let mut seed = 1_u64;
        let mut next = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as u8
        };
        // Stereo, two frames, 60 ms, empty and too long are refused.
        for bad in [&[0x0c_u8, 1][..], &[0x09, 1], &[0x18, 1], &[], &[0x08; 161]] {
            assert!(decoder.decode(bad, &mut pcm).is_err(), "{bad:?}");
        }
        for _ in 0..2_000 {
            let len = usize::from(next()) % MAX_VOICE_PACKET_BYTES + 1;
            let mut packet: Vec<u8> = (0..len).map(|_| next()).collect();
            packet[0] = [0x08, 0x28, 0x48, 0x68, 0x78, 0x98, 0xb8, 0xd8, 0xf8][len % 9];
            let _ = decoder.decode(&packet, &mut pcm);
            let _ = decoder.recover(&packet, &mut pcm);
            assert!(pcm.iter().all(|s| s.abs() <= 1.0));
        }
    }

    #[test]
    fn samples_that_are_no_numbers_are_silence() {
        let mut encoder = VoiceEncoder::new(VoiceEncodeSettings::default()).unwrap();
        let mut packet = Vec::new();
        encoder
            .encode(&[f32::NAN; VOICE_FRAME], &mut packet)
            .unwrap();
        encoder.reset().unwrap();
        encoder
            .encode(&[f32::INFINITY; VOICE_FRAME], &mut packet)
            .unwrap();
    }
}
