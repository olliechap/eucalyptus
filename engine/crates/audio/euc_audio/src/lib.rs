//! Audio engine: sound events and banks, 3D spatialisation, voice management, parameters,
//! a bus mixer, and a real-time output thread.
//!
//! The game thread owns an [`AudioEngine`]. Once a frame [`AudioEngine::update`] spatialises
//! voices, picks the real ones and sends commands through a lock-free queue to the
//! [`AudioRenderer`], which mixes without allocating or locking. The renderer runs inside the
//! device callback (feature `device`), on the calling thread for headless use, or wherever the
//! caller puts it ([`AudioEngine::with_renderer`]).
//!
//! Retro games make their sound on a Game Boy-style chip in `euc_audio_chip`, which loads its
//! songs through [`AudioEngine::load_media_looped`] like any other media.
//!
//! For competitive cues: a spherical-head HRTF for a voice budget on headphones,
//! distance bands that pick an event's samples by range, duck rules capped at 3 dB in a
//! competitive mix, direct-path occlusion from the game's raycasts ([`AcousticQuery`]), a
//! speed-of-sound delay past 50 m, and the `euc.audio.event_to_device` latency marker.
//!
//! Music that follows the game is a [`MusicSet`]: states made of segments, segments made of layers
//! that an intensity fades in and out, changes on the next beat or bar, and stingers. The game
//! drives it through [`AudioEngine::music_mut`].
//!
//! Toss, call, and crowd samples are game content and do not live here.

#![deny(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod capture;
mod codec;
mod cue;
mod engine;
mod event;
mod mic;
mod music;
mod output;
mod ring;
mod rt;
mod search;
mod source;
mod spatial;
mod stream;

#[cfg(feature = "device")]
mod device;

use euc_reflect::settings::SettingValue;
use thiserror::Error;

#[cfg(feature = "tools")]
pub use agent_surface::{AudioSurface, AUDIO_CAPTURE_DIR};
pub use capture::{capture, compare_pcm, encode_wav16, Capture, Pcm, PcmDiff, MAX_CAPTURE_FRAMES};
pub use codec::{
    decode_media, encode_media, media_format, no_opus_reason, open_decoder, opus_decodes,
    MediaCodec, StreamDecoder, StreamFormat, ADPCM_BLOCK_FRAMES, NO_OPUS, NO_WEBCODECS, OPUS,
    WEB_OPUS,
};
pub use cue::{
    capped_duck_db, combine_rays, hrtf_for, occlusion_rays, speed_of_sound_delay_ms, AcousticQuery,
    AcousticRay, DistanceBands, DuckRule, HrtfParams, LatencyMarker, OcclusionResult,
    COMPETITIVE_DUCK_CAP_DB, HEAD_RADIUS_M, HRTF_DELAY_FRAMES, LATENCY_BUDGET_MS, LATENCY_MARKER,
    SPEED_OF_SOUND_FROM_M,
};
pub use engine::{
    AudioEngine, AudioStats, BankHandle, CaptionCue, MediaId, MixSettings, OcclusionTimer,
    OutputInfo, PlayOptions, VoiceInfo, MUSIC_SCORE_BUS, MUSIC_STINGER_BUS, OCCLUSION_HARD_LIMIT_S,
    OCCLUSION_RAY_BUDGET, OCCLUSION_TARGET_S, STANDARD_BUSES, STEAL_FADE_MS,
};
pub use euc_audio_types::{
    EventInstance, GameplayLoudness, LoudnessKind, MusicStateId, SoundSink, StingerId,
};
pub use event::{
    AttenuationCurve, AttenuationShape, ContainerNode, InstanceLimits, ParamBinding, ParamDesc,
    ParamId, ParamTarget, SoundBank, SoundCone, SoundEvent, SoundEventId, SpatialMode, StealPolicy,
    SwitchId, VoicePriority, BANK_VERSION,
};
pub use mic::{MicFeed, MicStream, MIC_RATE};
pub use music::{
    MusicEnd, MusicLayer, MusicPosition, MusicSegment, MusicSet, MusicState, MusicStateDef,
    MusicTransition, Quantise, Stinger, TempoChange, TempoMap, MUSIC_SET_VERSION,
};
pub use output::{OutputFeed, OutputHost, OutputLost, OutputStream};
pub use rt::{AudioRenderer, BLOCK, MAX_BUSES};
pub use source::{LiveSound, SoundSource, SourceFormat};
pub use spatial::{
    apparent_spread_deg, doppler_pitch, pan, ChannelGains, EmitterPose, ListenerPose,
    OutputProfile, MAX_CHANNELS, SPEED_OF_SOUND_M_S,
};

#[cfg(feature = "device")]
pub use device::{list_input_devices, list_output_devices};

/// Settings keys this crate reads.
pub const SETTING_MASTER_DB: &str = "snd.master_db";
pub const SETTING_MUSIC_DB: &str = "snd.music_db";
pub const SETTING_SFX_DB: &str = "snd.sfx_db";
pub const SETTING_DIALOGUE_DB: &str = "snd.dialogue_db";
pub const SETTING_UI_DB: &str = "snd.ui_db";
pub const SETTING_AMBIENCE_DB: &str = "snd.ambience_db";
pub const SETTING_VOICE_DB: &str = "snd.voice_db";
/// The microphone's name, for [`MicStream::open`]; empty is the system's default.
pub const SETTING_INPUT_DEVICE: &str = "snd.input_device";
pub const SETTING_MUTE_UNFOCUSED: &str = "snd.mute_unfocused";
pub const SETTING_OUTPUT_DEVICE: &str = "snd.output_device";
pub const SETTING_OUTPUT: &str = "snd.output";
pub const SETTING_MONO: &str = "snd.mono";
pub const SETTING_DYNAMIC_RANGE: &str = "snd.dynamic_range";
pub const SETTING_BUFFER_FRAMES: &str = "snd.buffer_frames";
pub const SETTING_MAX_VOICES: &str = "snd.max_voices";
pub const SETTING_MAX_STREAMS: &str = "snd.max_streams";
pub const SETTING_STREAM_BUFFER_MS: &str = "snd.stream_buffer_ms";
pub const SETTING_MAX_VIRTUAL_VOICES: &str = "snd.max_virtual_voices";
pub const SETTING_MEMORY_BUDGET_MB: &str = "snd.memory_budget_mb";
pub const SETTING_HRTF: &str = "snd.hrtf";
pub const SETTING_HRTF_VOICES: &str = "snd.hrtf_voices";
pub const SETTING_OCCLUSION_RATE_HZ: &str = "snd.occlusion_rate_hz";
pub const SETTING_COMPETITIVE_MIX: &str = "snd.competitive_mix";
pub const SETTING_SPEED_OF_SOUND_CAP_MS: &str = "snd.speed_of_sound_cap_ms";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BusId(pub u32);

#[derive(Clone, Debug)]
pub struct Bus {
    pub id: BusId,
    pub parent: Option<BusId>,
    pub volume_db: f32,
    /// The bus's echo, set with [`AudioEngine::set_bus_echo`] (AUD-24).
    pub echo: Option<Echo>,
    /// How fast the bus's voices play, 1 for normal, set with [`AudioEngine::set_bus_speed`]
    /// (KERN-52).
    pub speed: f32,
}

/// The slowest and fastest a bus plays ([`AudioEngine::set_bus_speed`]); at 0 it holds.
pub const BUS_SPEED_RANGE: std::ops::RangeInclusive<f32> = 0.0625..=4.0;

/// Longest echo delay a bus takes, in seconds.
pub const MAX_ECHO_DELAY_S: f32 = 2.0;
/// Highest echo feedback; more is clamped to it, so the loop always dies away.
pub const MAX_ECHO_FEEDBACK: f32 = 0.95;

/// An echo on a bus (AUD-24): a delay line whose output feeds back into it through a one-pole
/// low-pass, so each repeat is quieter and darker than the one before. It sits after the bus's
/// own low-pass and before its volume, so the bus volume also scales the tail.
///
/// Every sound on the bus, and on the buses under it, shares the one echo: put a game's music and
/// sounds under one bus with an echo and they sound in the same space. The output is the dry
/// signal plus `wet` times the delayed one.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Echo {
    /// Time between repeats, clamped to (0, [`MAX_ECHO_DELAY_S`]].
    pub delay_s: f32,
    /// How much of each repeat goes round again, clamped to 0..=[`MAX_ECHO_FEEDBACK`].
    pub feedback: f32,
    /// Cutoff of the low-pass in the loop; at or above 0.45 of the sample rate the loop is open.
    pub lowpass_hz: f32,
    /// Level of the delayed signal added to the dry one, clamped to 0..=1.
    pub wet: f32,
}

impl Echo {
    /// An echo with every field in its range, or `None` when one is not a finite number.
    pub fn clamped(self) -> Option<Self> {
        let all = [self.delay_s, self.feedback, self.lowpass_hz, self.wet];
        if !all.iter().all(|v| v.is_finite()) {
            return None;
        }
        Some(Self {
            delay_s: self.delay_s.clamp(0.0, MAX_ECHO_DELAY_S),
            feedback: self.feedback.clamp(0.0, MAX_ECHO_FEEDBACK),
            lowpass_hz: self.lowpass_hz.max(0.0),
            wet: self.wet.clamp(0.0, 1.0),
        })
    }
}

/// Engine configuration. Most fields come from `snd.*` settings through
/// [`AudioConfig::from_settings`].
#[derive(Clone, Debug, PartialEq)]
pub struct AudioConfig {
    pub sample_rate: u32,
    /// Device buffer size asked for, in frames.
    pub buffer_frames: u32,
    /// Voices the audio thread mixes at once.
    pub max_real_voices: u16,
    /// Voices tracked in all, real and virtual.
    pub max_virtual_voices: u32,
    pub output: OutputProfile,
    /// Loaded media may not exceed this.
    pub memory_budget_bytes: u64,
    /// Output device name; empty is the system default.
    pub output_device: String,
    pub media_slots: u32,
    /// Streamed voices that may be real at once (`snd.max_streams`).
    pub max_streams: u16,
    /// How far ahead of the mixer each stream's ring is kept, in milliseconds
    /// (`snd.stream_buffer_ms`).
    pub stream_buffer_ms: u32,
    /// Seed for variation picks.
    pub seed: u64,
    /// Simulation tick rate, for [`AudioEngine::post_at_tick`].
    pub tick_hz: u32,
    pub mix: MixSettings,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            buffer_frames: 256,
            max_real_voices: 256,
            max_virtual_voices: 8192,
            output: OutputProfile::Stereo,
            memory_budget_bytes: 312 * 1024 * 1024,
            output_device: String::new(),
            media_slots: 1024,
            max_streams: 32,
            stream_buffer_ms: 500,
            seed: 0x5eed,
            tick_hz: 120,
            mix: MixSettings::default(),
        }
    }
}

impl AudioConfig {
    /// Reads the `snd.*` settings this crate supports. Missing values keep the defaults and
    /// out-of-range ones are clamped.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut config = Self::default();
        let int = |key: &str, min: i64, max: i64| {
            get(key)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .map(|v| (v as i64).clamp(min, max))
        };
        if let Some(v) = int(SETTING_BUFFER_FRAMES, 64, 1024) {
            config.buffer_frames = v as u32;
        }
        if let Some(v) = int(SETTING_MAX_VOICES, 16, 1024) {
            config.max_real_voices = v as u16;
        }
        if let Some(v) = int(SETTING_MAX_VIRTUAL_VOICES, 256, 8192) {
            config.max_virtual_voices = v as u32;
        }
        if let Some(v) = int(SETTING_MAX_STREAMS, 1, 256) {
            config.max_streams = v as u16;
        }
        if let Some(v) = int(SETTING_STREAM_BUFFER_MS, 250, 2000) {
            config.stream_buffer_ms = v as u32;
        }
        if let Some(v) = int(SETTING_MEMORY_BUDGET_MB, 32, 2048) {
            config.memory_budget_bytes = v as u64 * 1024 * 1024;
        }
        if let Some(name) = get(SETTING_OUTPUT_DEVICE).and_then(|v| v.as_str().map(str::to_string))
        {
            config.output_device = name;
        }
        if let Some(profile) = get(SETTING_OUTPUT)
            .as_ref()
            .and_then(|v| v.as_str())
            .and_then(OutputProfile::from_setting)
        {
            config.output = profile;
        }
        config.mix = MixSettings::from_settings(&get);
        config
    }
}

impl MixSettings {
    /// Reads bus volumes, mono, night mode, mute when unfocused, and the cue-bar settings: HRTF,
    /// its voice budget, the occlusion rate, the competitive mix and the speed-of-sound cap.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut mix = Self::default();
        let keys = [
            SETTING_MASTER_DB,
            SETTING_MUSIC_DB,
            SETTING_SFX_DB,
            SETTING_DIALOGUE_DB,
            SETTING_UI_DB,
            SETTING_AMBIENCE_DB,
            SETTING_VOICE_DB,
        ];
        for (i, key) in keys.iter().enumerate() {
            if let Some(db) = get(key).and_then(|v| v.as_f64()).filter(|v| v.is_finite()) {
                mix.bus_db[i] = db.clamp(-100.0, 0.0) as f32;
            }
        }
        if let Some(v) = get(SETTING_MUTE_UNFOCUSED).and_then(|v| v.as_bool()) {
            mix.mute_unfocused = v;
        }
        if let Some(v) = get(SETTING_MONO).and_then(|v| v.as_bool()) {
            mix.mono = v;
        }
        if let Some(v) = get(SETTING_DYNAMIC_RANGE) {
            mix.night = v.as_str() == Some("night");
        }
        if let Some(v) = get(SETTING_HRTF).and_then(|v| v.as_bool()) {
            mix.hrtf = v;
        }
        if let Some(v) = get(SETTING_COMPETITIVE_MIX).and_then(|v| v.as_bool()) {
            mix.competitive = v;
        }
        let int = |key: &str, lo: f64, hi: f64| {
            get(key)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(lo, hi))
        };
        if let Some(v) = int(SETTING_HRTF_VOICES, 0.0, 256.0) {
            mix.hrtf_voices = v as u16;
        }
        if let Some(v) = int(SETTING_OCCLUSION_RATE_HZ, 5.0, 60.0) {
            mix.occlusion_rate_hz = v as u32;
        }
        if let Some(v) = int(SETTING_SPEED_OF_SOUND_CAP_MS, 0.0, 1000.0) {
            mix.speed_of_sound_cap_ms = v as u32;
        }
        mix
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AudioError {
    #[error("unknown bus {0:?}")]
    UnknownBus(BusId),
    #[error("no output device is open")]
    NoDevice,
    #[error("audio device: {0}")]
    Device(String),
    #[error("unknown sound event {0:?}")]
    UnknownEvent(SoundEventId),
    #[error("sound event {0:?} refused by its instance limits")]
    Limited(SoundEventId),
    #[error("loading media would exceed the audio memory budget")]
    BudgetExceeded,
    #[error("sound bank {0}: {1}")]
    BankLoad(String, String),
    #[error("audio config: {0}")]
    Config(String),
    #[error("this engine renders on a device or split renderer, not through mix")]
    NotHeadless,
    #[error("media: {0}")]
    Decode(String),
}

/// Decibels to linear gain. -100 dB and below is silence.
pub fn db_to_gain(db: f32) -> f32 {
    if !db.is_finite() || db <= -100.0 {
        return 0.0;
    }
    10f32.powf(db / 20.0)
}

/// Gain shelf for a vertical gap. Same height is 1. A large gap falls toward 0.25.
pub fn height_gain(listener_y: f32, source_y: f32) -> f32 {
    let gap = (source_y - listener_y).abs();
    (1.0 / (1.0 + gap)).clamp(0.25, 1.0)
}

/// Stereo gains from a 3D listener and source. Distance includes height.
/// The height shelf is applied on top of the horizontal pan.
pub fn spatial_gains(listener: [f32; 3], source: [f32; 3]) -> (f32, f32) {
    let dx = source[0] - listener[0];
    let dy = source[1] - listener[1];
    let dz = source[2] - listener[2];
    let distance = (dx * dx + dy * dy + dz * dz).sqrt().max(0.05);
    let (left, right) = stereo_gains(listener[0], source[0], distance);
    let shelf = height_gain(listener[1], source[1]);
    (left * shelf, right * shelf)
}

/// Constant-power pan from a listener to a source on the horizontal axis.
/// `distance` is in the same units as the positions.
pub fn stereo_gains(listener_x: f32, source_x: f32, distance: f32) -> (f32, f32) {
    let distance = distance.max(0.05);
    let atten = (1.0 / distance).min(1.0);
    let pan = ((source_x - listener_x) / distance).clamp(-1.0, 1.0);
    let angle = (pan + 1.0) * 0.25 * std::f32::consts::PI;
    (angle.cos() * atten, angle.sin() * atten)
}

#[cfg(test)]
mod tests;
