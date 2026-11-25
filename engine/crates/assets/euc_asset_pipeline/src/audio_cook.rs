//! The audio cook (APIPE-08): which codec a sound cooks to, and the encode. Short sounds stay
//! 16-bit PCM (or IMA ADPCM when an asset asks); music, dialogue, ambiences and anything past
//! `snd.opus_min_ms` cook to Opus at 48 kHz. Every output is `EAM1` media, which `Content` hands
//! to the audio engine as it is.
//!
//! A project that ships no Opus sets `snd.cook_opus: false`: `Auto` then cooks long sounds to IMA
//! ADPCM, and an asset that asks for Opus is an error. Encoding Opus needs this crate's `opus`
//! feature (on by default); a build without it refuses a sound that resolves to Opus rather than
//! cook something else than the release cook would (AUD-12).

use std::path::Path;
use std::sync::OnceLock;

use euc_asset_db::ImporterMeta;
use euc_audio_codec::{setting_keys as keys, MediaCodec};
#[cfg(feature = "opus")]
use euc_audio_codec::{OpusEncodeSettings, OpusSignal};
use euc_reflect::settings::{SettingValue, Values};

use crate::{AssetError, PcmWav};

/// Which codec an asset asks for (the importer setting `codec`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioCodecChoice {
    /// Opus for long sounds and the long-form categories, else PCM16.
    #[default]
    Auto,
    Pcm16,
    ImaAdpcm,
    Opus,
}

/// What a sound is for (the importer setting `category`): it picks the bitrate and, with
/// `Auto`, whether the sound cooks to Opus at any length.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoundCategory {
    #[default]
    Sfx,
    Ui,
    Music,
    Dialogue,
    Ambience,
}

/// One sound's cook settings, from its importer settings (`codec`, `category`, `kbps`,
/// `loop_start` in source frames). They are part of the source's cache key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioCookSettings {
    pub codec: AudioCodecChoice,
    pub category: SoundCategory,
    pub kbps: Option<u16>,
    pub loop_start: Option<u64>,
}

impl AudioCookSettings {
    pub fn from_importer(importer: Option<&ImporterMeta>) -> Result<Self, AssetError> {
        let mut out = Self::default();
        let Some(importer) = importer else {
            return Ok(out);
        };
        let bad = |key: &str, value: &SettingValue| {
            AssetError::Format(format!("audio setting {key}: {value:?} is not allowed"))
        };
        for (key, value) in &importer.settings {
            match key.as_str() {
                "codec" => {
                    out.codec = match value.as_str() {
                        Some("auto") => AudioCodecChoice::Auto,
                        Some("pcm16") => AudioCodecChoice::Pcm16,
                        Some("ima_adpcm") => AudioCodecChoice::ImaAdpcm,
                        Some("opus") => AudioCodecChoice::Opus,
                        _ => return Err(bad(key, value)),
                    }
                }
                "category" => {
                    out.category = match value.as_str() {
                        Some("sfx") => SoundCategory::Sfx,
                        Some("ui") => SoundCategory::Ui,
                        Some("music") => SoundCategory::Music,
                        Some("dialogue") => SoundCategory::Dialogue,
                        Some("ambience") => SoundCategory::Ambience,
                        _ => return Err(bad(key, value)),
                    }
                }
                "kbps" => {
                    out.kbps = Some(
                        value
                            .as_f64()
                            .filter(|k| k.fract() == 0.0 && (6.0..=510.0).contains(k))
                            .map(|k| k as u16)
                            .ok_or_else(|| bad(key, value))?,
                    )
                }
                "loop_start" => {
                    out.loop_start = Some(
                        value
                            .as_f64()
                            .filter(|f| f.fract() == 0.0 && *f >= 0.0 && *f < 2f64.powi(53))
                            .map(|f| f as u64)
                            .ok_or_else(|| bad(key, value))?,
                    )
                }
                _ => {}
            }
        }
        Ok(out)
    }
}

/// The project's Opus settings (`audio-engine.settings.ron`, "Data formats and schemas").
/// Its `Debug` output is the cook's cache key, so a new field must be written there too or it
/// will not reach the key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct OpusCookSettings {
    /// `snd.opus_min_ms`: the shortest sound `Auto` cooks to Opus.
    pub min_ms: u32,
    /// Stereo bitrates by category, in kbps; mono media uses 60% of them, except dialogue,
    /// whose value is already a mono bitrate.
    pub music_kbps: u16,
    pub ambience_kbps: u16,
    pub dialogue_kbps: u16,
    pub sfx_kbps: u16,
    /// `snd.cook_opus`: whether the cook may write Opus at all (AUD-12).
    pub cook_opus: bool,
}

impl Default for OpusCookSettings {
    fn default() -> Self {
        Self {
            min_ms: 10_000,
            music_kbps: 128,
            ambience_kbps: 96,
            dialogue_kbps: 64,
            sfx_kbps: 96,
            cook_opus: true,
        }
    }
}

impl std::fmt::Debug for OpusCookSettings {
    /// The audio steps' cache key reads this. `cook_opus` shows only when it is off, so the
    /// keys of projects that cook Opus are the same as before the setting existed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut out = f.debug_struct("OpusCookSettings");
        out.field("min_ms", &self.min_ms)
            .field("music_kbps", &self.music_kbps)
            .field("ambience_kbps", &self.ambience_kbps)
            .field("dialogue_kbps", &self.dialogue_kbps)
            .field("sfx_kbps", &self.sfx_kbps);
        if !self.cook_opus {
            out.field("cook_opus", &false);
        }
        out.finish()
    }
}

impl OpusCookSettings {
    /// The project's saved values for the audio module, relative to the project.
    pub const CONFIG_PATH: &'static str = "config/audio-engine.ron";

    pub fn from_values(values: &Values) -> Self {
        let mut out = Self::default();
        let int = |key: &str, min: f64, max: f64| {
            values
                .get(key)
                .and_then(SettingValue::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(min, max))
        };
        if let Some(v) = int(keys::OPUS_MIN_MS, 1000.0, 600_000.0) {
            out.min_ms = v as u32;
        }
        if let Some(v) = int(keys::OPUS_MUSIC_KBPS, 32.0, 256.0) {
            out.music_kbps = v as u16;
        }
        if let Some(v) = int(keys::OPUS_AMBIENCE_KBPS, 32.0, 256.0) {
            out.ambience_kbps = v as u16;
        }
        if let Some(v) = int(keys::OPUS_DIALOGUE_KBPS, 16.0, 160.0) {
            out.dialogue_kbps = v as u16;
        }
        if let Some(v) = int(keys::OPUS_SFX_KBPS, 32.0, 256.0) {
            out.sfx_kbps = v as u16;
        }
        if let Some(on) = values.get(keys::COOK_OPUS).and_then(SettingValue::as_bool) {
            out.cook_opus = on;
        }
        out
    }

    /// The project's values; unset keys and a missing file keep the defaults.
    pub fn load(project_root: &Path) -> Result<Self, AssetError> {
        let path = project_root.join(Self::CONFIG_PATH);
        match std::fs::read_to_string(&path) {
            Ok(text) => Values::from_ron(&text)
                .map(|values| Self::from_values(&values))
                .map_err(|e| AssetError::Ron(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(AssetError::Cook(format!("{}: {e}", path.display()))),
        }
    }
}

/// Whether [`choose_codec`] can pick Opus for this sound before its length is known: an explicit
/// PCM16 or IMA ADPCM never does, nor does `Auto` in a project with `snd.cook_opus` off.
pub fn may_choose_opus(settings: &AudioCookSettings, opus: &OpusCookSettings) -> bool {
    match settings.codec {
        AudioCodecChoice::Pcm16 | AudioCodecChoice::ImaAdpcm => false,
        AudioCodecChoice::Opus => true,
        AudioCodecChoice::Auto => opus.cook_opus,
    }
}

/// What an audio step's output depends on beyond its source and importer settings: the
/// project's Opus settings and the codec's fingerprint, and, only when the sound may cook to Opus
/// (libopus's float maths), the target triple and this host's maths (`PerHost`). PCM16 and IMA
/// ADPCM are integer outputs every host writes alike, so their key is portable (APIPE-34, item 3).
/// Settings that do not read are keyed `PerHost`; the cook then refuses them.
pub fn audio_output_key(importer: Option<&ImporterMeta>, opus: &OpusCookSettings) -> String {
    let portable = AudioCookSettings::from_importer(importer)
        .is_ok_and(|settings| !may_choose_opus(&settings, opus));
    if portable {
        format!("{opus:?}; {}", euc_audio_codec::FINGERPRINT)
    } else {
        format!("{opus:?}; {}", audio_host_key())
    }
}

/// The codec a sound cooks to.
pub fn choose_codec(
    wav: &PcmWav,
    settings: &AudioCookSettings,
    opus: &OpusCookSettings,
) -> MediaCodec {
    match settings.codec {
        AudioCodecChoice::Pcm16 => MediaCodec::Pcm16,
        AudioCodecChoice::ImaAdpcm => MediaCodec::ImaAdpcm,
        AudioCodecChoice::Opus => MediaCodec::Opus,
        AudioCodecChoice::Auto => {
            let long_form = matches!(
                settings.category,
                SoundCategory::Music | SoundCategory::Dialogue | SoundCategory::Ambience
            );
            let frames = wav.samples.len() as u64 / u64::from(wav.channels.max(1));
            let ms = frames * 1000 / u64::from(wav.sample_rate.max(1));
            if !(long_form || ms >= u64::from(opus.min_ms)) {
                MediaCodec::Pcm16
            } else if opus.cook_opus {
                MediaCodec::Opus
            } else {
                MediaCodec::ImaAdpcm
            }
        }
    }
}

/// Cooks one sound to `EAM1` media.
pub fn cook_sound(
    wav: &PcmWav,
    settings: &AudioCookSettings,
    opus: &OpusCookSettings,
) -> Result<Vec<u8>, AssetError> {
    let fail = |e: euc_audio_codec::CodecError| AssetError::Format(format!("audio: {}", e.0));
    let channels = usize::from(wav.channels);
    if !(1..=2).contains(&channels) {
        return Err(AssetError::Format(format!(
            "audio: {channels} channels; media holds mono or stereo only"
        )));
    }
    // A NaN or infinity in the source is a corrupt asset, refused by name whatever the codec
    // (APIPE-34, item 7); the report names the asset.
    euc_audio_codec::refuse_non_finite(&wav.samples, channels).map_err(fail)?;
    let frames = wav.samples.len() / channels;
    if settings.loop_start.is_some_and(|l| l >= frames as u64) {
        return Err(AssetError::Format(
            "audio: the loop starts past the end".into(),
        ));
    }
    let codec = choose_codec(wav, settings, opus);
    if codec != MediaCodec::Opus {
        return euc_audio_codec::encode_media(codec, &wav.samples, channels, wav.sample_rate)
            .map_err(fail);
    }
    if !opus.cook_opus {
        return Err(AssetError::Format(format!(
            "audio: the asset asks for Opus, but `{}` is false for this project",
            keys::COOK_OPUS
        )));
    }
    cook_opus(wav, settings, opus)
}

/// What cooking a sound to Opus says in a build without the `opus` feature.
pub const NO_OPUS_COOK: &str = "audio: this sound cooks to Opus, but this build has no Opus \
     encoder; enable the `opus` feature of euc_asset_pipeline (on by default), or set \
     `snd.cook_opus: false` in config/audio-engine.ron so the project cooks no Opus";

#[cfg(not(feature = "opus"))]
fn cook_opus(
    _wav: &PcmWav,
    _settings: &AudioCookSettings,
    _opus: &OpusCookSettings,
) -> Result<Vec<u8>, AssetError> {
    Err(AssetError::Format(NO_OPUS_COOK.into()))
}

#[cfg(feature = "opus")]
fn cook_opus(
    wav: &PcmWav,
    settings: &AudioCookSettings,
    opus: &OpusCookSettings,
) -> Result<Vec<u8>, AssetError> {
    let fail = |e: euc_audio_codec::CodecError| AssetError::Format(format!("audio: {}", e.0));
    let channels = usize::from(wav.channels);
    // Stereo whose channels are identical cooks as mono.
    let (samples, channels) = if channels == 2
        && wav
            .samples
            .as_chunks::<2>()
            .0
            .iter()
            .all(|f| f[0].to_bits() == f[1].to_bits())
    {
        (wav.samples.iter().step_by(2).copied().collect(), 1)
    } else {
        (wav.samples.clone(), channels)
    };
    let (samples, loop_start) =
        euc_audio_codec::resample_to_48k(&samples, channels, wav.sample_rate, settings.loop_start)
            .map_err(fail)?;
    let encode = OpusEncodeSettings {
        kbps: opus_kbps(settings, opus, channels),
        signal: if settings.category == SoundCategory::Dialogue {
            OpusSignal::Voice
        } else {
            OpusSignal::Music
        },
        lsb_depth: if is_16_bit(&wav.samples) { 16 } else { 24 },
    };
    euc_audio_codec::encode_opus(&samples, channels, loop_start, encode).map_err(fail)
}

/// The bitrate a sound encodes at: the asset's own, or its category's.
pub fn opus_kbps(settings: &AudioCookSettings, opus: &OpusCookSettings, channels: usize) -> u16 {
    if let Some(kbps) = settings.kbps {
        return kbps;
    }
    let stereo = match settings.category {
        SoundCategory::Dialogue => return opus.dialogue_kbps,
        SoundCategory::Music => opus.music_kbps,
        SoundCategory::Ambience => opus.ambience_kbps,
        SoundCategory::Sfx | SoundCategory::Ui => opus.sfx_kbps,
    };
    if channels == 1 {
        ((u32::from(stereo) * 6 + 5) / 10) as u16
    } else {
        stereo
    }
}

/// Whether every sample is a 16-bit value, so the source had 16 bits.
#[cfg(feature = "opus")]
fn is_16_bit(samples: &[f32]) -> bool {
    samples
        .iter()
        .all(|s| (*s * 32768.0).fract() == 0.0 && (-1.0..1.0).contains(s))
}

/// What keys the audio steps beside their inputs: the codec's fingerprint, the target triple
/// and this host's maths (`PerHost`, APIPE-08 decision Addendum A.4).
pub fn audio_host_key() -> &'static str {
    static KEY: OnceLock<String> = OnceLock::new();
    KEY.get_or_init(|| {
        format!(
            "{}; {}; math {}",
            euc_audio_codec::FINGERPRINT,
            host_triple(),
            host_math_hex()
        )
    })
}

/// The host math fingerprint, in hex; computed once per process. A build without the `opus`
/// feature encodes no Opus, so the host's maths cannot change its output: `none`.
pub fn host_math_hex() -> &'static str {
    static HEX: OnceLock<String> = OnceLock::new();
    HEX.get_or_init(|| {
        #[cfg(feature = "opus")]
        let hex = euc_audio_codec::host_math_fingerprint()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        #[cfg(not(feature = "opus"))]
        let hex = "none".to_string();
        hex
    })
}

/// The target this cook runs on, as architecture, OS and C runtime.
pub fn host_triple() -> String {
    let env = if cfg!(target_env = "gnu") {
        "gnu"
    } else if cfg!(target_env = "musl") {
        "musl"
    } else if cfg!(target_env = "msvc") {
        "msvc"
    } else {
        "none"
    };
    format!("{}-{}-{env}", std::env::consts::ARCH, std::env::consts::OS)
}
