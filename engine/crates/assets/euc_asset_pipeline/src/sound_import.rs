//! Sounds from FLAC, Ogg Vorbis and MP3 files (AUD-28), read with `symphonia` into the PCM a WAV
//! reads to; the cook then treats every sound alike. They need this crate's `sounds` feature (on
//! by default, native only): a build without it names the feature.
//!
//! `symphonia` is MPL-2.0, so it is linked only where sources are read (AUD-D12). A game plays its
//! cooked package, whose sounds the engine's own codec decodes.
//!
//! The silence an encoder adds at each end is cut where the file says how long it is, so a loop
//! stays a loop. A file that is cut short or damaged is an error, not a shorter sound, wherever the
//! file lets a reader tell. An MP3 without its encoder's length note, or a FLAC without its length
//! and checksum, can be cut short unnoticed, and most MP3 frames have no checksum to fail.

use crate::{AssetError, AssetFormat, PcmWav};

/// Reads a sound of any format the cook takes.
pub fn decode_sound(format: AssetFormat, bytes: &[u8]) -> Result<PcmWav, AssetError> {
    match format {
        AssetFormat::Flac | AssetFormat::Ogg | AssetFormat::Mp3 => decode_compressed(format, bytes),
        _ => crate::decode_wav(bytes),
    }
}

/// What a FLAC, Ogg or MP3 sound's cook output depends on beyond the file: the decoder's version
/// and, for Vorbis and MP3, whose decoders use floating-point maths, the kind of host. A FLAC file
/// reads to the same samples everywhere. Empty for a WAV, whose key stays as it was.
pub(crate) fn sound_import_key(format: AssetFormat) -> String {
    match format {
        AssetFormat::Flac => format!("; {DECODER}"),
        AssetFormat::Ogg | AssetFormat::Mp3 => format!(
            "; {DECODER} on {}",
            String::from_utf8_lossy(euc_ddc::host_tag())
        ),
        _ => String::new(),
    }
}

/// Changes when a file could read to other samples: with the version of `symphonia`'s crates in
/// the lock file, which a test compares, or with the code below.
const DECODER: &str = "symphonia 0.6.1, import 1";

#[cfg(not(sounds))]
fn decode_compressed(format: AssetFormat, _bytes: &[u8]) -> Result<PcmWav, AssetError> {
    Err(AssetError::Format(format!(
        "{}: this build reads WAV sounds only; enable the `sounds` feature of \
         euc_asset_pipeline (on by default), or load the cooked package",
        format.extension()
    )))
}

/// The most samples one file may hold: 93 minutes of 48 kHz mono, or 46 of stereo. A small damaged
/// FLAC file can claim far more than memory holds.
#[cfg(sounds)]
const MAX_SAMPLES: usize = 1 << 28;

/// `bytes` past the ID3v2 tag they start with, if any. A tag may hold a cover picture larger than
/// the stretch `symphonia` looks for a sound in, or one with bytes that look like the start of it.
#[cfg(sounds)]
fn after_id3<'a>(name: &str, bytes: &'a [u8]) -> Result<&'a [u8], AssetError> {
    // "ID3", two version bytes, flags, and the length in four bytes of 7 bits.
    let Some((head, _)) = bytes.split_first_chunk::<10>() else {
        return Ok(bytes);
    };
    if &head[..3] != b"ID3" || head[6..].iter().any(|b| b & 0x80 != 0) {
        return Ok(bytes);
    }
    let length = head[6..]
        .iter()
        .fold(0, |length, b| length << 7 | usize::from(*b));
    let footer = if head[5] & 0x10 != 0 { 10 } else { 0 };
    bytes.get(10 + length + footer..).ok_or_else(|| {
        AssetError::Format(format!(
            "{name}: the file is cut short: its tag is longer than the file"
        ))
    })
}

#[cfg(sounds)]
fn decode_compressed(format: AssetFormat, bytes: &[u8]) -> Result<PcmWav, AssetError> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
    use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
    use symphonia::core::meta::MetadataOptions;

    let name = format.extension();
    let bytes = after_id3(name, bytes)?;
    let fail = |what: String| AssetError::Format(format!("{name}: {what}"));
    // Its cache key says that every host reads it alike, which an Ogg under this name is not.
    if format == AssetFormat::Flac && !bytes.starts_with(b"fLaC") {
        return Err(fail("the file is not a FLAC".into()));
    }
    let source = MediaSourceStream::new(
        Box::new(std::io::Cursor::new(bytes.to_vec())),
        MediaSourceStreamOptions::default(),
    );
    let mut file = symphonia::default::get_probe()
        .probe(
            &Hint::new(),
            source,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| fail(format!("not a sound this reads: {e}")))?;
    let track = file
        .default_track(TrackType::Audio)
        .ok_or_else(|| fail("the file holds no sound".into()))?;
    let id = track.id;
    // Without an encoder's note of its padding, an MP3's length is a guess from its size.
    let length = track
        .num_frames
        .filter(|_| format != AssetFormat::Mp3 || track.delay.is_some());
    let params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or_else(|| fail("the file does not say how its sound is coded".into()))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default().verify(true))
        .map_err(|e| {
            fail(format!(
                "its sound is coded in a way this does not read ({e}); FLAC, Vorbis and MP3 are read"
            ))
        })?;

    let mut out = PcmWav {
        sample_rate: 0,
        channels: 0,
        samples: Vec::new(),
    };
    let mut packet_samples = Vec::new();
    while let Some(packet) = file
        .next_packet()
        .map_err(|e| fail(format!("the file is damaged: {e}")))?
    {
        if packet.track_id != id {
            continue;
        }
        let decoded = decoder
            .decode(&packet)
            .map_err(|e| fail(format!("the file is damaged: {e}")))?;
        let spec = decoded.spec();
        let layout = (spec.rate(), spec.channels().count() as u16);
        if out.channels == 0 {
            (out.sample_rate, out.channels) = layout;
        } else if (out.sample_rate, out.channels) != layout {
            return Err(fail(
                "its sample rate or channels change part of the way through".into(),
            ));
        }
        if out.samples.len() + decoded.samples_interleaved() > MAX_SAMPLES {
            return Err(fail(format!(
                "longer than the {MAX_SAMPLES} samples one sound may hold; split it"
            )));
        }
        packet_samples.resize(decoded.samples_interleaved(), 0.0f32);
        decoded.copy_to_slice_interleaved(&mut packet_samples);
        out.samples.extend_from_slice(&packet_samples);
    }
    if out.channels == 0 || out.sample_rate == 0 || out.samples.is_empty() {
        return Err(fail("the file holds no sound".into()));
    }
    let frames = (out.samples.len() / usize::from(out.channels)) as u64;
    if let Some(length) = length.filter(|length| frames < *length) {
        return Err(fail(format!(
            "the file is cut short: {frames} of {length} frames"
        )));
    }
    if decoder.finalize().verify_ok == Some(false) {
        return Err(fail(
            "the file is damaged: its samples do not match its checksum".into(),
        ));
    }
    Ok(out)
}

#[cfg(all(test, sounds))]
mod tests {
    use super::*;

    const WAV: &[u8] = include_bytes!("../tests/fixtures/sounds/two_tones.wav");
    const FLAC: &[u8] = include_bytes!("../tests/fixtures/sounds/two_tones.flac");
    const OGG: &[u8] = include_bytes!("../tests/fixtures/sounds/two_tones.ogg");
    const MP3: &[u8] = include_bytes!("../tests/fixtures/sounds/two_tones.mp3");

    #[test]
    fn a_flac_reads_to_the_wavs_samples() {
        let wav = decode_sound(AssetFormat::Wav, WAV).unwrap();
        assert_eq!((wav.sample_rate, wav.channels), (44_100, 2));
        assert_eq!(decode_sound(AssetFormat::Flac, FLAC).unwrap(), wav);
    }

    /// Both formats add silence at each end. Without the cut, the MP3 is 1,647 frames longer and
    /// every sample is late, so the difference is as large as the sound.
    #[test]
    fn an_ogg_and_an_mp3_line_up_with_the_wav() {
        let wav = decode_sound(AssetFormat::Wav, WAV).unwrap();
        for (format, bytes) in [(AssetFormat::Ogg, OGG), (AssetFormat::Mp3, MP3)] {
            let sound = decode_sound(format, bytes).unwrap();
            assert_eq!((sound.sample_rate, sound.channels), (44_100, 2));
            assert_eq!(sound.samples.len(), wav.samples.len(), "{format:?}");
            let worst = (sound.samples.iter().zip(&wav.samples))
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(worst < 0.03, "{format:?} is off by {worst}");
        }
    }

    #[test]
    fn a_cut_or_damaged_file_is_an_error_and_never_a_shorter_sound() {
        for (format, bytes) in [
            (AssetFormat::Flac, FLAC),
            (AssetFormat::Ogg, OGG),
            (AssetFormat::Mp3, MP3),
        ] {
            for len in [0, 3, 40, bytes.len() / 3, bytes.len() * 2 / 3] {
                let err = decode_sound(format, &bytes[..len]).unwrap_err();
                assert!(err.to_string().contains(format.extension()), "{err}");
            }
        }
        // One wrong bit in the coded sound.
        for (format, bytes) in [(AssetFormat::Flac, FLAC), (AssetFormat::Ogg, OGG)] {
            let mut bad = bytes.to_vec();
            let at = bad.len() - bad.len() / 8;
            bad[at] ^= 0x10;
            assert!(decode_sound(format, &bad).is_err(), "{format:?}");
        }
        assert!(decode_sound(AssetFormat::Flac, OGG).is_err());
        assert!(decode_sound(AssetFormat::Mp3, b"plain text, not a sound at all").is_err());
    }

    /// An MP3 behind a tag of `length` bytes that says it has `claims`.
    fn tagged(length: usize, claims: usize) -> Vec<u8> {
        let mut bytes = b"ID3\x04\0\0".to_vec();
        bytes.extend([21, 14, 7, 0].map(|shift| (claims >> shift & 0x7f) as u8));
        // A picture full of what looks like the start of an MP3 frame.
        bytes.extend([0xff, 0xfb, 0x90, 0x64].iter().cycle().take(length));
        bytes.extend(MP3);
        bytes
    }

    #[test]
    fn an_mp3_with_a_large_picture_in_its_tag_reads_the_same() {
        let plain = decode_sound(AssetFormat::Mp3, MP3).unwrap();
        for length in [0, 4_000, 3 << 20] {
            let sound = decode_sound(AssetFormat::Mp3, &tagged(length, length)).unwrap();
            assert_eq!(sound, plain, "{length}");
        }
        let err = decode_sound(AssetFormat::Mp3, &tagged(100, 1 << 20)).unwrap_err();
        assert!(err.to_string().contains("its tag is longer"), "{err}");
    }

    #[test]
    fn the_cache_key_names_the_decoder_in_the_lock_file() {
        let lock = include_str!("../../../../Cargo.lock");
        // Every crate of the decoder: one can take a patch by itself.
        let versions: Vec<&str> = lock
            .split("[[package]]")
            .filter(|p| p.contains("name = \"symphonia"))
            .filter_map(|p| p.split("version = \"").nth(1)?.split('"').next())
            .collect();
        assert!(versions.len() >= 8, "{versions:?}");
        for version in versions {
            assert!(DECODER.starts_with(&format!("symphonia {version},")));
        }
        assert_eq!(sound_import_key(AssetFormat::Wav), "");
        assert!(!sound_import_key(AssetFormat::Flac).contains(" on "));
        assert!(sound_import_key(AssetFormat::Mp3).contains(" on "));
    }
}
