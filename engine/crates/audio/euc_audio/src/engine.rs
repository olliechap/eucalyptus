//! The game-thread half of the engine: events, parameters, spatialisation and voice selection.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

use euc_audio_types::SoundSink;
use euc_ecs::Entity;
use euc_kernel::code_pin::Pinned;
use euc_math::{Rng, StreamId, Vec2, Vec3};

use crate::cue::{
    capped_duck_db, combine_rays, hrtf_for, occlusion_rays, speed_of_sound_delay_ms, AcousticQuery,
    DistanceBands, DuckRule, HrtfParams, LatencyMarker, OcclusionResult,
};
use crate::event::{
    ContainerNode, ParamBinding, ParamDesc, ParamId, ParamTarget, SoundBank, SoundEvent,
    SoundEventId, SpatialMode, StealPolicy, SwitchId, VoicePriority,
};
use crate::music::{Action, Level, MusicSet, MusicState};
use crate::output::{open_stream, FeedLink, HostRef, OutputHost, StreamRef};
use crate::ring::{channel, Consumer, Producer};
use crate::rt::{
    AudioRenderer, GainMatrix, Media, RtCommand, RtEchoParams, RtEvent, RtShared, VoiceStart,
    MAX_BUSES,
};
use crate::search::{Found, Look, Search};
use crate::source::{GameSource, LiveSound, SoundSource, SourceFormat};
use crate::spatial::{
    apparent_spread_deg, doppler_pitch, pan, EmitterPose, ListenerPose, OutputProfile, MAX_CHANNELS,
};
use crate::stream::{Refiller, StreamFeed};
use crate::{
    db_to_gain, AudioConfig, AudioError, Bus, BusId, Echo, EventInstance, BUS_SPEED_RANGE,
};

/// How long a voice that was never heard waits at its start for a slot (AUD-33).
const SLOT_WAIT_MS: u32 = 250;

/// Fade used when a voice is stolen or promoted.
pub const STEAL_FADE_MS: u32 = 10;
const COMMAND_RING: usize = 4096;
const EVENT_RING: usize = 4096;

/// Names of the buses every engine starts with, in id order.
pub const STANDARD_BUSES: [&str; 7] = [
    "master", "music", "sfx", "dialogue", "ui", "ambience", "voice",
];

/// The bus the music's layers play on, under `music`; [`AudioEngine::load_music`] adds it.
pub const MUSIC_SCORE_BUS: &str = "music.score";
/// The bus the music's stingers play on, under `music`; [`AudioEngine::load_music`] adds it.
pub const MUSIC_STINGER_BUS: &str = "music.stinger";
const MUSIC_UNLOAD_FADE_MS: u16 = 100;

/// A loaded media item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaId(pub u32);

/// The events one [`SoundBank`] added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BankHandle {
    pub name: String,
    pub events: Vec<SoundEventId>,
}

/// A caption for an event that started, for the game to forward to the UI.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptionCue {
    pub caption: String,
    /// Listener-relative direction on the ground plane (x right, y forward); `None` for 2D.
    pub direction: Option<Vec2>,
    pub importance: u8,
}

/// Engine counters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioStats {
    pub real_voices: u32,
    pub virtual_voices: u32,
    pub instances: u32,
    pub max_real_voices: u32,
    pub max_virtual_voices: u32,
    pub frames_rendered: u64,
    pub callbacks: u64,
    /// Device errors, which include underruns.
    pub underruns: u64,
    pub last_callback_us: f32,
    pub max_callback_us: f32,
    /// Last callback time over the time its frames last.
    pub rt_load: f32,
    pub media_bytes: u64,
    /// Bytes held by open streams' rings, charged to the same budget as `media_bytes`
    /// (AUD-15).
    pub stream_bytes: u64,
    pub posts_refused: u64,
    pub voices_stolen: u64,
    pub voices_dropped: u64,
    /// Real voices on the HRTF path after the last update.
    pub hrtf_voices: u32,
    /// Occlusion rays cast so far.
    pub occlusion_rays: u64,
    /// The rays the next occlusion round may cast: [`OCCLUSION_RAY_BUDGET`], halved after a
    /// round over the 0.40 ms hard limit and doubled back after one within the 0.20 ms target
    /// (AUD-16).
    pub occlusion_ray_budget: u64,
    /// Real voices playing streamed media.
    pub streams: u32,
    /// Mixer blocks in which a stream's ring ran dry, so the voice played silence.
    pub stream_underruns: u64,
    /// The least lead any playing stream's ring had after a mixer block, in milliseconds of
    /// media; `None` before a stream plays.
    pub stream_min_lead_ms: Option<f32>,
    /// Whole decodes at load still waiting for a browser's WebCodecs (AUD-20).
    pub pending_decodes: u32,
    /// Whole decodes at load that failed ([`AudioEngine::last_decode_error`] says why).
    pub decode_failures: u64,
}

/// One voice, as [`AudioEngine::voices`] reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceInfo {
    pub instance: EventInstance,
    /// The event that started it; `None` for media played directly.
    pub event: Option<String>,
    pub media: Option<String>,
    pub bus: BusId,
    /// Mixed on the audio thread now, rather than tracked as virtual.
    pub real: bool,
    pub priority: VoicePriority,
    pub gain: f32,
    pub looping: bool,
}

/// Mixer-side settings the engine applies. See [`AudioEngine::set_mix_settings`].
#[derive(Clone, Debug, PartialEq)]
pub struct MixSettings {
    /// Settings volume per standard bus, in dB, in [`STANDARD_BUSES`] order.
    pub bus_db: [f32; STANDARD_BUSES.len()],
    pub mute_unfocused: bool,
    pub mono: bool,
    pub night: bool,
    /// `snd.hrtf`: per-voice HRTF on headphones.
    pub hrtf: bool,
    /// `snd.hrtf_voices`: the most voices on the HRTF path at once.
    pub hrtf_voices: u16,
    /// `snd.occlusion_rate_hz`: how often occlusion rays are cast.
    pub occlusion_rate_hz: u32,
    /// `snd.competitive_mix`: the competitive rules (the 3 dB duck cap).
    pub competitive: bool,
    /// `snd.speed_of_sound_cap_ms`: the most a far 3D event starts late; 0 turns the delay off.
    pub speed_of_sound_cap_ms: u32,
}

impl Default for MixSettings {
    fn default() -> Self {
        Self {
            bus_db: [0.0; STANDARD_BUSES.len()],
            mute_unfocused: true,
            mono: false,
            night: false,
            hrtf: false,
            hrtf_voices: 64,
            occlusion_rate_hz: 30,
            competitive: false,
            speed_of_sound_cap_ms: 300,
        }
    }
}

struct BusState {
    name: String,
    bindings: Vec<(ParamId, ParamTarget, Vec<[f32; 2]>)>,
    sent: Option<(f32, f32)>,
    /// Frames the audio thread's echo line for this bus holds; 0 before it has one.
    echo_line_frames: usize,
}

enum MediaSlot {
    Free,
    Live {
        media: Arc<Media>,
        name: Option<String>,
        transient: bool,
    },
    /// Detached; waiting for the audio thread to give it back.
    Returning,
    /// Resident Opus media a browser's WebCodecs is still decoding whole (AUD-20): voices of it
    /// wait, unstarted, until [`AudioEngine::update`] finds the decode done and attaches it.
    Decoding {
        decode: Box<WholeDecode>,
        name: Option<String>,
    },
}

/// A whole decode by a decoder that answers later: every packet submitted at load, the frames
/// gathered as they arrive.
struct WholeDecode {
    decoder: Box<dyn crate::codec::StreamDecoder>,
    samples: Vec<f32>,
    channels: usize,
    sample_rate: u32,
    loop_start: usize,
    /// The bytes charged to the audio budget: the decoded samples' size.
    bytes: u64,
}

enum FlatNode {
    Sample {
        media: MediaId,
        volume_db: f32,
        pitch_semitones: f32,
        looping: bool,
    },
    Random {
        children: Vec<usize>,
        avoid_repeat: bool,
        volume_jitter_db: f32,
        pitch_jitter_semitones: f32,
    },
    Sequence {
        children: Vec<usize>,
    },
    Layer {
        children: Vec<usize>,
    },
    Switch {
        group: SwitchId,
        cases: Vec<(SwitchId, usize)>,
        default: Option<usize>,
    },
    Blend {
        param: ParamId,
        children: Vec<(f32, usize)>,
        follow_pitch: bool,
    },
}

/// One blend above a voice, with all it needs: its event may be loaded anew while it plays.
#[derive(Clone, Copy, Debug)]
struct BlendStage {
    param: ParamId,
    /// The parameter's value while nobody has set it.
    default: f32,
    at: f32,
    /// The places of its neighbours, if it has them.
    below: Option<f32>,
    above: Option<f32>,
    follow_pitch: bool,
}

impl BlendStage {
    /// How loud the voice is with the parameter at `value`: 1 in its own place, 0 from the next.
    fn gain(&self, value: f32) -> f32 {
        let (next, away) = if value < self.at {
            (self.below, self.at - value)
        } else {
            (self.above, value - self.at)
        };
        let Some(next) = next else { return 1.0 };
        let share = away / (next - self.at).abs();
        if share < 1.0 {
            (share * std::f32::consts::FRAC_PI_2).cos()
        } else {
            0.0
        }
    }

    fn pitch(&self, value: f32) -> f32 {
        if self.follow_pitch {
            (value / self.at).clamp(0.5, 2.0)
        } else {
            1.0
        }
    }
}

struct LoadedEvent {
    event: SoundEvent,
    bus: BusId,
    nodes: Vec<FlatNode>,
    random_last: Vec<Option<usize>>,
    sequence_next: Vec<usize>,
    params: Vec<(ParamId, ParamDesc)>,
    bindings: Vec<(ParamId, ParamBinding)>,
    last_post_frame: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
struct Ramp {
    value: f32,
    target: f32,
    per_frame: f32,
}

impl Ramp {
    fn at(value: f32) -> Self {
        Self {
            value,
            target: value,
            per_frame: 0.0,
        }
    }

    fn advance(&mut self, frames: u64) {
        // A game may update more often than the device takes a block.
        if self.value == self.target || frames == 0 {
            return;
        }
        let delta = self.per_frame * frames as f32;
        if delta <= 0.0 || (self.target - self.value).abs() <= delta {
            self.value = self.target;
        } else {
            self.value += delta * (self.target - self.value).signum();
        }
    }
}

struct Instance {
    id: u64,
    event: Option<SoundEventId>,
    emitter: Option<u64>,
    params: Vec<(ParamId, Ramp)>,
    /// 0 to 1 after a post that fades in, from `begins`.
    fade_in: Ramp,
    /// The frame its voices start in: a far sound is heard late.
    begins: u64,
    posted_frame: u64,
    stopping: bool,
    audibility: f32,
}

struct GameVoice {
    key: u64,
    instance: u64,
    event: Option<SoundEventId>,
    emitter: Option<u64>,
    media: MediaId,
    bus: BusId,
    priority: VoicePriority,
    gain: f32,
    pitch: f32,
    /// Left (-1) to right (1) on the front pair, for 2D voices (AUD-13); 0 is centred.
    pan: f32,
    looping: bool,
    position: f64,
    /// The frame up to which a virtual voice's position is counted.
    clock: u64,
    /// Whether it waits at its start (AUD-33).
    waits: Waits,
    start_frame: u64,
    rt: Option<(u32, u32)>,
    demoting: bool,
    stopping: bool,
    finished: bool,
    resumed: bool,
    doppler: f32,
    audibility: f32,
    sent: Option<(GainMatrix, f64, f32)>,
    hrtf_sent: Option<HrtfParams>,
    /// When it was posted, for the latency marker (posts that start at once only).
    posted_at: Option<Instant>,
    /// A real voice of streamed media: its decoder and ring.
    stream: Option<Arc<StreamFeed>>,
    /// A voice of the music system (AUD-08): its key there and its level over time. It is
    /// always real, and stays locked to the clock from `start_frame`.
    music: Option<(u64, Level)>,
    /// The blends it is under, from the outside in.
    blends: Vec<BlendStage>,
}

/// Whether a voice that has not been heard yet stays at its start, rather than counting the time
/// since it was asked for (AUD-33). It does until the first update that could start it, so a slow
/// frame between the two cuts nothing off.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Waits {
    /// No update has seen it.
    First,
    /// An update chose it to be heard, but another voice was still fading out of its slot. It
    /// waits for the next update, and for later ones up to this frame.
    Slot(u64),
    /// It was heard, or was left silent, and keeps time.
    No,
}

#[derive(Clone, Copy)]
struct VoiceMix {
    gains: GainMatrix,
    step: f64,
    lowpass: f32,
    audibility: f32,
    /// Its blends have it out of hearing: it is no voice that was stolen.
    blended_out: bool,
    doppler: f32,
    /// The ear gains (times the voice's gain) and parameters when this voice can take the
    /// HRTF path.
    hrtf: Option<(GainMatrix, HrtfParams)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RtSlot {
    Free,
    Busy(u64),
}

/// What the renderer is attached to.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Backend {
    /// The engine renders on the calling thread through `mix`.
    Headless(AudioRenderer),
    /// The renderer was handed to the caller.
    Split,
    /// The output waits for the player's first gesture (AUD-19): the engine keeps the renderer
    /// and mixes on the calling thread, as a headless engine does, until
    /// [`AudioEngine::user_gesture`] opens the output.
    Held(AudioRenderer, HostRef),
    /// A stream plays.
    Playing(Playing),
    /// There is no device now (AUD-30, AUD-32): a search looks for one, and the engine mixes on
    /// the calling thread meanwhile.
    Lost(Lost),
}

/// A stream on an open device.
pub(crate) struct Playing {
    /// Dropped before the link takes the renderer back.
    stream: StreamRef,
    link: FeedLink,
    host: HostRef,
}

/// An engine that has no device now.
pub(crate) struct Lost {
    /// `None` until the stream that went away lets it go.
    renderer: Option<AudioRenderer>,
    /// The link of that stream.
    link: Option<FeedLink>,
    search: Search,
    /// What the search opened, until the renderer is back.
    found: Option<Found>,
}

/// A device plays at least this long before another is looked for, so one that opens and fails
/// at once is not opened over and over.
const REOPEN_AFTER: Duration = Duration::from_secs(1);

/// The open output, when there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputInfo {
    pub device: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub buffer_frames: Option<u32>,
}

/// How [`AudioEngine::play_media_with`] plays media (AUD-13).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayOptions {
    /// Linear gain.
    pub volume: f32,
    /// Left (-1) to right (1) on the front pair; 0 is centred. The far side fades and the
    /// near side keeps its level.
    pub pan: f32,
    /// A playback-rate factor: 2 is an octave up, 0.5 an octave down (clamped to 1/16 to 16).
    pub pitch: f32,
    /// Loops from the media's loop point.
    pub looping: bool,
}

impl Default for PlayOptions {
    fn default() -> Self {
        Self {
            volume: 1.0,
            pan: 0.0,
            pitch: 1.0,
            looping: false,
        }
    }
}

/// The audio engine's game-thread handle.
///
/// Gameplay posts events by id, sets parameters, and moves the listener and emitters; once a
/// frame [`AudioEngine::update`] spatialises every voice, picks which ones are real, and sends
/// the audio thread its commands. The audio thread ([`AudioRenderer`]) only mixes.
pub struct AudioEngine {
    pub(crate) config: AudioConfig,
    channels: usize,
    buses: Vec<Bus>,
    bus_state: Vec<BusState>,
    media: Vec<MediaSlot>,
    media_names: BTreeMap<String, MediaId>,
    media_bytes: u64,
    events: BTreeMap<SoundEventId, LoadedEvent>,
    instances: Vec<Instance>,
    voices: Vec<GameVoice>,
    rt_slots: Vec<RtSlot>,
    rt_generation: Vec<u32>,
    listener: ListenerPose,
    emitters: BTreeMap<u64, EmitterPose>,
    switches: BTreeMap<(Option<u64>, SwitchId), SwitchId>,
    globals: BTreeMap<ParamId, Ramp>,
    rng: Rng,
    next_instance: u64,
    next_voice: u64,
    tx: Producer<RtCommand>,
    rx: Consumer<RtEvent>,
    overflow: Vec<RtCommand>,
    shared: Arc<RtShared>,
    pub(crate) backend: Backend,
    pub(crate) output: Option<OutputInfo>,
    last_frame: u64,
    settings: MixSettings,
    focused: bool,
    master_sent: Option<(bool, bool, bool)>,
    captions: Vec<CaptionCue>,
    stats: AudioStats,
    /// Why the last whole decode by WebCodecs failed (AUD-20).
    last_decode_error: Option<String>,
    /// Set by [`AudioEngine::answer_opus_later`]: Opus decoders answer only as far as it lets
    /// them, as a browser's WebCodecs answers on later frames.
    opus_gate: Option<crate::codec::OpusGate>,
    order: Vec<usize>,
    distance_bands: Option<DistanceBands>,
    /// Duck rules and the ducking each applies now, in dB.
    ducks: Vec<(DuckRule, f32)>,
    acoustics: Option<Box<dyn AcousticQuery + Send>>,
    /// Per emitter: the occlusion in force and the last cast's result it moves toward.
    occlusion: BTreeMap<u64, (OcclusionResult, OcclusionResult)>,
    occlusion_due: u64,
    /// How many rays the next round may cast, and where the round robin goes on (AUD-16).
    occlusion_budget: RayBudget,
    occlusion_cursor: usize,
    /// What times an occlusion round for the budget: `None` is the wall clock (AUD-16).
    occlusion_timer: Option<OcclusionTimer>,
    latency: LatencyMarker,
    /// The music system, and the buses under `music` its layers and its stingers play on.
    music: MusicState,
    music_buses: Option<(BusId, BusId)>,
    /// Where stream refills run; `None` refills on the game thread in `update`.
    jobs: Option<Arc<euc_kernel::JobSystem>>,
    /// Refills streams between frames while a device plays (AUD-31).
    refiller: Option<Refiller>,
    /// Whether the game paused the output ([`AudioEngine::set_output_paused`]).
    paused: bool,
    /// When a device was last opened.
    opened_at: Option<Instant>,
}

/// A bus speed as it is played: 0 holds, and anything else is inside [`BUS_SPEED_RANGE`].
fn bus_speed(speed: f32) -> f32 {
    if speed <= 0.0 {
        0.0
    } else {
        speed.clamp(*BUS_SPEED_RANGE.start(), *BUS_SPEED_RANGE.end())
    }
}

/// `host` with a pin on its code.
fn pinned_host(host: impl OutputHost) -> HostRef {
    let host: Box<dyn OutputHost> = Box::new(host);
    let pin = OutputHost::code_pin(&*host, "the audio engine's output host");
    Pinned::new(host, pin)
}

impl AudioEngine {
    /// A headless engine: [`AudioEngine::mix`] renders on the calling thread. No device opens.
    pub fn new(config: AudioConfig) -> Result<Self, AudioError> {
        let (mut engine, renderer) = Self::with_renderer(config)?;
        engine.backend = Backend::Headless(renderer);
        Ok(engine)
    }

    /// An engine and its renderer, split: the caller runs [`AudioRenderer::process`] wherever it
    /// wants, such as its own audio callback or an offline render.
    pub fn with_renderer(config: AudioConfig) -> Result<(Self, AudioRenderer), AudioError> {
        let channels = config.output.channels();
        let sample_rate = config.sample_rate;
        Self::build(config, sample_rate, channels)
    }

    pub(crate) fn build(
        config: AudioConfig,
        sample_rate: u32,
        channels: usize,
    ) -> Result<(Self, AudioRenderer), AudioError> {
        if sample_rate == 0 {
            return Err(AudioError::Config("sample rate is 0".into()));
        }
        let mut config = config;
        config.sample_rate = sample_rate;
        let real = usize::from(config.max_real_voices.max(1));
        let slots = config.media_slots.max(1) as usize;
        let (tx, commands) = channel(COMMAND_RING);
        let (events, rx) = channel(EVENT_RING);
        let shared = Arc::new(RtShared::default());
        let renderer = AudioRenderer::new(
            sample_rate,
            channels,
            real,
            slots,
            commands,
            events,
            Arc::clone(&shared),
        );
        let seed = config.seed;
        let mut engine = Self {
            channels: renderer.channels(),
            config,
            buses: Vec::new(),
            bus_state: Vec::new(),
            media: (0..slots).map(|_| MediaSlot::Free).collect(),
            media_names: BTreeMap::new(),
            media_bytes: 0,
            events: BTreeMap::new(),
            instances: Vec::new(),
            voices: Vec::new(),
            rt_slots: vec![RtSlot::Free; real],
            rt_generation: vec![0; real],
            listener: ListenerPose::default(),
            emitters: BTreeMap::new(),
            switches: BTreeMap::new(),
            globals: BTreeMap::new(),
            rng: Rng::stream(seed, StreamId::from_name("euc_audio.variations")),
            next_instance: 1,
            next_voice: 1,
            tx,
            rx,
            overflow: Vec::new(),
            shared,
            backend: Backend::Split,
            output: None,
            last_frame: 0,
            settings: MixSettings::default(),
            focused: true,
            master_sent: None,
            captions: Vec::new(),
            stats: AudioStats::default(),
            last_decode_error: None,
            opus_gate: None,
            order: Vec::new(),
            distance_bands: None,
            ducks: Vec::new(),
            acoustics: None,
            occlusion: BTreeMap::new(),
            occlusion_due: 0,
            occlusion_budget: RayBudget::default(),
            occlusion_timer: None,
            occlusion_cursor: 0,
            latency: LatencyMarker::default(),
            music: MusicState::default(),
            music_buses: None,
            jobs: None,
            refiller: None,
            paused: false,
            opened_at: None,
        };
        for (i, name) in STANDARD_BUSES.iter().enumerate() {
            let parent = if i == 0 { None } else { Some(BusId(0)) };
            engine.push_bus(name, parent, 0.0);
        }
        engine.settings.bus_db = [0.0; STANDARD_BUSES.len()];
        let settings = engine.config.mix.clone();
        engine.settings = settings;
        engine.update();
        Ok((engine, renderer))
    }

    pub fn config(&self) -> &AudioConfig {
        &self.config
    }

    /// Output channels, from the output profile.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// The open output device, or [`AudioError::NoDevice`] for a headless engine. An output
    /// that waits for a gesture ([`AudioEngine::output_waiting`]) reports the device it chose.
    pub fn output_device(&self) -> Result<&OutputInfo, AudioError> {
        self.output.as_ref().ok_or(AudioError::NoDevice)
    }

    /// Plays on a device of `host`'s: a game's own output, or a test's stand-in.
    /// [`AudioEngine::open_device`] plays on the system's. The mixer renders `config.output`'s
    /// channels when the device has exactly that many, else stereo, which a device with more
    /// speakers plays on its front pair and a device with one as the mean of both.
    ///
    /// When the device goes away the engine looks for the next one on a thread of its own, so
    /// `host` is called there, and [`AudioEngine::update`] goes on with it from where the sounds
    /// were. Until there is one, [`AudioEngine::mixes_here`] is true.
    pub fn open_host(config: AudioConfig, host: impl OutputHost) -> Result<Self, AudioError> {
        let (mut engine, renderer, host) = Self::for_host(config, host)?;
        engine.start_output(renderer, host)?;
        Ok(engine)
    }

    /// As [`AudioEngine::open_host`] for a computer that has no output now: the engine is made
    /// without one and looks for one every few seconds, on a thread of its own, so a headset
    /// plugged in later is heard. Until then [`AudioEngine::mixes_here`] is true. Its speakers
    /// are not known yet, so the mixer renders stereo at the rate `config` asks for.
    pub fn wait_for_host(config: AudioConfig, host: impl OutputHost) -> Result<Self, AudioError> {
        let host = pinned_host(host);
        let mut config = config;
        if config.output.channels() != OutputProfile::Stereo.channels() {
            config.output = OutputProfile::Stereo;
        }
        let (rate, channels) = (config.sample_rate, config.output.channels());
        let (mut engine, renderer) = Self::build(config, rate, channels)?;
        let look = engine.look(host, None, REOPEN_AFTER);
        engine.backend = Backend::Lost(Lost {
            renderer: Some(renderer),
            link: None,
            search: Search::start(look),
            found: None,
        });
        Ok(engine)
    }

    /// As [`AudioEngine::open_host`], but the output waits for the player's first gesture
    /// ([`AudioEngine::user_gesture`]).
    #[cfg_attr(not(any(test, feature = "device")), allow(dead_code))]
    pub(crate) fn hold_host(
        config: AudioConfig,
        host: impl OutputHost,
    ) -> Result<Self, AudioError> {
        let (mut engine, renderer, host) = Self::for_host(config, host)?;
        engine.backend = Backend::Held(renderer, host);
        Ok(engine)
    }

    /// An engine for the device `host` finds, which [`Self::start_output`] opens.
    fn for_host(
        config: AudioConfig,
        host: impl OutputHost,
    ) -> Result<(Self, AudioRenderer, HostRef), AudioError> {
        let mut host = pinned_host(host);
        let info = host.find(&config)?;
        let mut config = config;
        if usize::from(info.channels) != config.output.channels() {
            config.output = OutputProfile::Stereo;
        }
        let channels = config.output.channels();
        let (mut engine, renderer) = Self::build(config, info.sample_rate, channels)?;
        engine.output = Some(info);
        Ok((engine, renderer, host))
    }

    /// Starts the device `host` found last (`self.output`) and gives it the renderer. An error
    /// leaves the engine holding both until the next gesture.
    fn start_output(
        &mut self,
        renderer: AudioRenderer,
        mut host: HostRef,
    ) -> Result<(), AudioError> {
        let opened = match &self.output {
            Some(info) => open_stream(
                &mut host,
                info,
                self.channels,
                self.config.sample_rate,
                &self.shared,
            ),
            None => Err(AudioError::NoDevice),
        };
        match opened {
            Ok((stream, link)) => {
                self.play_on(renderer, stream, link, host);
                Ok(())
            }
            Err(e) => {
                self.backend = Backend::Held(renderer, host);
                Err(e)
            }
        }
    }

    /// Plays on a stream that has just started.
    fn play_on(
        &mut self,
        renderer: AudioRenderer,
        stream: StreamRef,
        mut link: FeedLink,
        host: HostRef,
    ) {
        if self.paused {
            let _ = stream.set_paused(true);
        }
        link.play(renderer);
        self.backend = Backend::Playing(Playing { stream, link, host });
        self.opened_at = Some(Instant::now());
        if self.refiller.is_none() {
            self.refiller = Refiller::start(self.config.stream_buffer_ms);
        }
    }

    /// What a search needs to open a device for this engine.
    fn look(&self, host: HostRef, gone: Option<StreamRef>, wait: Duration) -> Look {
        Look {
            host,
            gone,
            wait,
            config: self.config.clone(),
            channels: self.channels,
            shared: Arc::clone(&self.shared),
        }
    }

    /// Whether the output waits for the player's first gesture (a browser's autoplay
    /// policy). Until then the engine mixes on the game thread into nothing, as a headless
    /// engine does, so voices play on silently and end.
    pub fn output_waiting(&self) -> bool {
        matches!(self.backend, Backend::Held(..))
    }

    /// Whether the engine has no device now and looks for one: after one went away, or since
    /// [`AudioEngine::wait_for_host`].
    pub fn looks_for_device(&self) -> bool {
        matches!(self.backend, Backend::Lost(_))
    }

    /// Whether nothing else pulls samples now, so the caller must [`AudioEngine::mix`] each
    /// frame's worth to keep sounds moving: a headless engine, an output that waits for a
    /// gesture, or one with no device now. While this is false, call
    /// [`AudioEngine::update`] each frame instead.
    pub fn mixes_here(&self) -> bool {
        match &self.backend {
            Backend::Headless(_) | Backend::Held(..) => true,
            Backend::Lost(..) => !self.paused,
            Backend::Split | Backend::Playing(_) => false,
        }
    }

    /// The player pressed a key, clicked or touched: opens and starts an output that waited
    /// for it, or resumes a browser output the page left suspended. Does nothing otherwise,
    /// so a client can call it for every gesture. On an error the output keeps waiting and
    /// the next gesture tries again.
    pub fn user_gesture(&mut self) -> Result<(), AudioError> {
        if let Backend::Playing(playing) = &self.backend {
            return playing.stream.resume();
        }
        if !self.output_waiting() {
            return Ok(());
        }
        let Backend::Held(renderer, host) = std::mem::replace(&mut self.backend, Backend::Split)
        else {
            unreachable!("the output waits");
        };
        self.start_output(renderer, host)
    }

    /// Pauses the output device, or plays it again (PLAT-38: a browser page that is hidden).
    /// Paused, the audio thread mixes nothing, so every voice holds where it is until the
    /// output plays again; a browser's audio context is suspended. An engine without a device
    /// (headless, split, or still waiting for a gesture) does nothing.
    pub fn set_output_paused(&mut self, paused: bool) -> Result<(), AudioError> {
        match &self.backend {
            Backend::Playing(playing) => {
                // Kept even when the device refuses: it may have just gone away, and the next
                // one starts as the game last asked.
                self.paused = paused;
                playing.stream.set_paused(paused)?;
            }
            Backend::Lost(..) => self.paused = paused,
            _ => {}
        }
        Ok(())
    }

    /// Goes on to the next device once the one that played has gone away, or to the first that
    /// appears (AUD-30, AUD-32). The search closes the old stream, looks and opens on a thread of
    /// its own: a system may take many milliseconds over each.
    fn follow_output(&mut self) {
        if matches!(&self.backend, Backend::Playing(p) if p.link.is_lost()) {
            let Backend::Playing(Playing { stream, link, host }) =
                std::mem::replace(&mut self.backend, Backend::Split)
            else {
                unreachable!("a stream plays");
            };
            self.output = None;
            let played = self.opened_at.map_or(REOPEN_AFTER, |at| at.elapsed());
            let wait = REOPEN_AFTER.saturating_sub(played);
            self.backend = Backend::Lost(Lost {
                renderer: None,
                link: Some(link),
                search: Search::start(self.look(host, Some(stream), wait)),
                found: None,
            });
        }
        let Backend::Lost(lost) = &mut self.backend else {
            return;
        };
        if let (None, Some(link)) = (&lost.renderer, &lost.link) {
            lost.renderer = link.take_back();
        }
        if lost.found.is_none() {
            lost.found = lost.search.poll();
        }
        if lost.renderer.is_none() || lost.found.is_none() {
            return;
        }
        let Backend::Lost(Lost {
            renderer: Some(renderer),
            found: Some(found),
            ..
        }) = std::mem::replace(&mut self.backend, Backend::Split)
        else {
            unreachable!("both are there");
        };
        self.output = Some(found.info);
        self.play_on(renderer, found.stream, found.link, found.host);
    }

    // ---------------------------------------------------------------- buses

    pub fn master(&self) -> BusId {
        BusId(0)
    }

    /// The standard or added bus with this name.
    pub fn bus_named(&self, name: &str) -> Option<BusId> {
        self.bus_state
            .iter()
            .position(|b| b.name == name)
            .map(|i| BusId(i as u32))
    }

    pub fn buses(&self) -> &[Bus] {
        &self.buses
    }

    /// A bus's name: a standard bus's, or the one it was added with.
    pub fn bus_name(&self, bus: BusId) -> Option<&str> {
        self.bus_state.get(bus.0 as usize).map(|b| b.name.as_str())
    }

    /// The names of every loaded event, sorted.
    pub fn event_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.events.values().map(|e| e.event.name.clone()).collect();
        names.sort();
        names
    }

    /// Every voice not yet finished, real and virtual, for tools.
    pub fn voices(&self) -> Vec<VoiceInfo> {
        let media_name = |id: MediaId| {
            self.media_names
                .iter()
                .find(|(_, m)| **m == id)
                .map(|(name, _)| name.clone())
        };
        self.voices
            .iter()
            .filter(|v| !v.finished)
            .map(|v| VoiceInfo {
                instance: EventInstance(v.instance),
                event: v
                    .event
                    .and_then(|id| self.events.get(&id))
                    .map(|e| e.event.name.clone()),
                media: media_name(v.media),
                bus: v.bus,
                real: v.rt.is_some(),
                priority: v.priority,
                gain: v.gain,
                looping: v.looping,
            })
            .collect()
    }

    fn push_bus(&mut self, name: &str, parent: Option<BusId>, volume_db: f32) -> BusId {
        let id = BusId(self.buses.len() as u32);
        self.buses.push(Bus {
            id,
            parent,
            volume_db,
            echo: None,
            speed: 1.0,
        });
        self.bus_state.push(BusState {
            name: name.to_string(),
            bindings: Vec::new(),
            sent: None,
            echo_line_frames: 0,
        });
        id
    }

    /// Adds a bus under `parent` (the master when `None`).
    pub fn add_bus(&mut self, parent: Option<BusId>, volume_db: f32) -> Result<BusId, AudioError> {
        let name = format!("bus{}", self.buses.len());
        self.add_named_bus(&name, parent, volume_db)
    }

    /// Adds a named bus, so events can route to it by name.
    pub fn add_named_bus(
        &mut self,
        name: &str,
        parent: Option<BusId>,
        volume_db: f32,
    ) -> Result<BusId, AudioError> {
        if let Some(parent) = parent {
            self.bus(parent)?;
        }
        if self.buses.len() >= MAX_BUSES {
            return Err(AudioError::Config(format!("at most {MAX_BUSES} buses")));
        }
        if self.bus_named(name).is_some() {
            return Err(AudioError::Config(format!("bus {name} exists")));
        }
        Ok(self.push_bus(name, Some(parent.unwrap_or(BusId(0))), volume_db))
    }

    pub fn set_bus_volume_db(&mut self, bus: BusId, volume_db: f32) -> Result<(), AudioError> {
        self.bus_mut(bus)?.volume_db = volume_db;
        Ok(())
    }

    /// Plays everything on `bus`, and on the buses under it, at `speed` times its rate from the
    /// next update: slower is lower, as a tape slows, for sounds that slow down with the game
    /// (KERN-52). Speeds multiply down the bus tree, and the result is held to
    /// [`BUS_SPEED_RANGE`]. At 0 they are silent and hold where they are, for a paused game, and
    /// go on from there. A speed that is not a number is 1. The bus's echo and volume are left
    /// alone.
    pub fn set_bus_speed(&mut self, bus: BusId, speed: f32) -> Result<(), AudioError> {
        self.bus_mut(bus)?.speed = if speed.is_finite() {
            bus_speed(speed)
        } else {
            1.0
        };
        Ok(())
    }

    /// The speed voices on `bus` play at: its own times those of the buses over it.
    fn speed_on(&self, bus: BusId) -> f32 {
        let mut speed = 1.0;
        let mut at = Some(bus);
        while let Some(bus) = at.and_then(|b| self.buses.get(b.0 as usize)) {
            speed *= bus.speed;
            at = bus.parent;
        }
        bus_speed(speed)
    }

    /// Puts an echo on a bus, changes it, or takes it off with `None` (AUD-24). Everything that
    /// plays on the bus or on a bus under it goes through the one echo. Fields out of range are
    /// clamped (see [`Echo`]); a field that is not a finite number is refused.
    ///
    /// The delay line is allocated here, on the game thread, when the bus first gets an echo or
    /// a longer delay than its line holds, and the old line comes back to be freed here; the
    /// audio thread never allocates. Turning an echo off cuts its tail; turning it on again
    /// starts from silence.
    pub fn set_bus_echo(&mut self, bus: BusId, echo: Option<Echo>) -> Result<(), AudioError> {
        self.bus(bus)?;
        let echo = match echo {
            Some(e) => Some(
                e.clamped()
                    .ok_or_else(|| AudioError::Config(format!("echo {e:?} is not finite")))?,
            ),
            None => None,
        };
        let index = bus.0 as usize;
        let was_on = self.buses[index].echo.is_some();
        self.buses[index].echo = echo;
        let params = echo.map(|e| {
            let rate = self.config.sample_rate as f32;
            RtEchoParams {
                delay_frames: ((e.delay_s * rate).round() as usize).max(1),
                feedback: e.feedback,
                lowpass: one_pole(e.lowpass_hz, rate),
                wet: e.wet,
            }
        });
        let state = &mut self.bus_state[index];
        let line = match params {
            Some(p) if !was_on || p.delay_frames > state.echo_line_frames => {
                state.echo_line_frames = p.delay_frames;
                Some(vec![0.0f32; p.delay_frames * self.channels].into_boxed_slice())
            }
            _ => None,
        };
        self.send(RtCommand::Echo {
            bus: bus.0,
            params,
            line,
        });
        Ok(())
    }

    /// Drives a bus's volume or low-pass from a global parameter through a curve. This is how
    /// a game value such as height shapes a wind or crowd bus.
    pub fn bind_bus_param(
        &mut self,
        bus: BusId,
        param: ParamId,
        target: ParamTarget,
        curve: &[[f32; 2]],
    ) -> Result<(), AudioError> {
        self.bus(bus)?;
        if target == ParamTarget::PitchSemitones {
            return Err(AudioError::Config("buses have no pitch".into()));
        }
        self.bus_state[bus.0 as usize]
            .bindings
            .push((param, target, curve.to_vec()));
        Ok(())
    }

    fn bus(&self, id: BusId) -> Result<&Bus, AudioError> {
        self.buses
            .get(id.0 as usize)
            .ok_or(AudioError::UnknownBus(id))
    }

    fn bus_mut(&mut self, id: BusId) -> Result<&mut Bus, AudioError> {
        self.buses
            .get_mut(id.0 as usize)
            .ok_or(AudioError::UnknownBus(id))
    }

    // ---------------------------------------------------------------- media and banks

    /// Loads interleaved PCM (1 or 2 channels) under a name banks refer to. The samples are
    /// copied once, here; playing them later copies nothing.
    pub fn load_media(
        &mut self,
        name: &str,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
    ) -> Result<MediaId, AudioError> {
        if let Some(old) = self.media_names.get(name).copied() {
            self.unload_media(old);
        }
        self.load_media_looped(name, samples, channels, sample_rate, 0)
    }

    /// Like [`AudioEngine::load_media`], for media whose looping voices go back to frame
    /// `loop_start` rather than to the start: an intro that plays once, then a loop body.
    pub fn load_media_looped(
        &mut self,
        name: &str,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
        loop_start: usize,
    ) -> Result<MediaId, AudioError> {
        if let Some(old) = self.media_names.get(name).copied() {
            self.unload_media(old);
        }
        let id = self.attach_media(
            Some(name),
            samples,
            channels,
            sample_rate,
            loop_start,
            false,
        )?;
        self.media_names.insert(name.to_string(), id);
        Ok(id)
    }

    /// Loads encoded media (see [`crate::encode_media`]) to play from memory. IMA ADPCM stays
    /// encoded, a quarter the size of 16-bit PCM, and the mixer decodes it as it plays; 16-bit
    /// PCM is decoded once, here.
    pub fn load_media_encoded(
        &mut self,
        name: &str,
        bytes: impl Into<Arc<[u8]>>,
        loop_start: usize,
    ) -> Result<MediaId, AudioError> {
        self.load_encoded(name, bytes.into(), false, loop_start)
    }

    /// Loads encoded media that streams: each voice playing it gets its own decoder, run on
    /// kernel jobs (see [`AudioEngine::set_job_system`]), which keeps a ring of
    /// [`AudioConfig::stream_buffer_ms`] ahead of the mixer. At most
    /// [`AudioConfig::max_streams`] such voices are real at once; the rest stay virtual.
    pub fn load_media_streamed(
        &mut self,
        name: &str,
        bytes: impl Into<Arc<[u8]>>,
        loop_start: usize,
    ) -> Result<MediaId, AudioError> {
        self.load_encoded(name, bytes.into(), true, loop_start)
    }

    /// Loads a sound the game makes as it plays, under a name banks refer to: `open` gives each
    /// voice that plays it a [`SoundSource`] of its own, read ahead of the mixer as a streamed
    /// file is ([`AudioEngine::load_media_streamed`], whose limits count these too). It plays
    /// like any other media: [`AudioEngine::play_media`], or a bank event with a position,
    /// buses and ducking.
    pub fn load_sound_source(
        &mut self,
        name: &str,
        format: SourceFormat,
        open: impl Fn() -> Box<dyn SoundSource> + Send + Sync + 'static,
    ) -> Result<MediaId, AudioError> {
        self.load_made(name, GameSource::new(format, 0, open)?)
    }

    /// Loads a sound the game feeds: push samples into the [`LiveSound`] as they are made, and
    /// play the media with one voice at a time, since voices share the queue. The queue holds
    /// `room_ms` of sound, 1 second or so for samples made a frame at a time.
    pub fn load_live_sound(
        &mut self,
        name: &str,
        channels: usize,
        sample_rate: u32,
        room_ms: u32,
    ) -> Result<(MediaId, LiveSound), AudioError> {
        let format = SourceFormat {
            channels,
            sample_rate,
            frames: None,
        };
        let room = (u64::from(sample_rate) * u64::from(room_ms) / 1000).max(1) as usize;
        let bytes = room as u64 * channels as u64 * std::mem::size_of::<f32>() as u64;
        // Refused before the queue is made: bad channels, and one over the budget.
        let check = GameSource::new(format, bytes, || unreachable!("never opened"))?;
        if self.media_bytes + self.stream_bytes() + check.bytes > self.config.memory_budget_bytes {
            return Err(AudioError::BudgetExceeded);
        }
        let live = LiveSound::new(channels, room);
        let feed = live.clone();
        let source = GameSource::new(format, bytes, move || Box::new(feed.clone()))?;
        Ok((self.load_made(name, source)?, live))
    }

    fn load_made(&mut self, name: &str, source: GameSource) -> Result<MediaId, AudioError> {
        if let Some(old) = self.media_names.get(name).copied() {
            self.unload_media(old);
        }
        let id = self.attach(Some(name), Media::made(source), false)?;
        self.media_names.insert(name.to_string(), id);
        Ok(id)
    }

    fn load_encoded(
        &mut self,
        name: &str,
        bytes: Arc<[u8]>,
        streamed: bool,
        loop_start: usize,
    ) -> Result<MediaId, AudioError> {
        if let Some(old) = self.media_names.get(name).copied() {
            self.unload_media(old);
        }
        let format = crate::codec::media_format(&bytes)?;
        let later = euc_audio_codec::WEB_OPUS || self.opus_gate.is_some();
        if !streamed && format.codec == crate::MediaCodec::Opus && later {
            let id = self.start_whole_decode(name, bytes, format, loop_start)?;
            self.media_names.insert(name.to_string(), id);
            return Ok(id);
        }
        // Resident PCM16 and Opus are decoded whole here, so their declared decoded size is
        // checked against what the budget has left before anything is decoded or allocated, as
        // the browser's path does (AUD-23); `attach` checks the decoded media again.
        // Media too long to decode at once is left to the decode's own refusal.
        if !streamed
            && format.codec != crate::MediaCodec::ImaAdpcm
            && let Some(samples) = usize::try_from(format.frames)
                .ok()
                .and_then(|f| f.checked_mul(format.channels))
                .filter(|&n| n <= euc_audio_codec::MAX_WHOLE_DECODE_SAMPLES)
        {
            let declared = (samples * std::mem::size_of::<f32>()) as u64;
            if self.media_bytes + self.stream_bytes() + declared > self.config.memory_budget_bytes {
                return Err(AudioError::BudgetExceeded);
            }
        }
        let media = Media::encoded(bytes, streamed, loop_start)?;
        let id = self.attach(Some(name), media, false)?;
        self.media_names.insert(name.to_string(), id);
        Ok(id)
    }

    /// Resident Opus in a browser build (AUD-20): WebCodecs answers on later frames, so the whole
    /// decode a short sound gets at load is started here, every packet at once, and finished by
    /// [`AudioEngine::update`]. The decoded size is charged to the budget now.
    fn start_whole_decode(
        &mut self,
        name: &str,
        bytes: Arc<[u8]>,
        format: crate::StreamFormat,
        loop_start: usize,
    ) -> Result<MediaId, AudioError> {
        if self.opus_gate.is_none() && !euc_audio_codec::opus_decodes() {
            return Err(AudioError::Decode(euc_audio_codec::no_opus_reason().into()));
        }
        let samples = usize::try_from(format.frames)
            .ok()
            .and_then(|f| f.checked_mul(format.channels))
            .filter(|&n| n <= euc_audio_codec::MAX_WHOLE_DECODE_SAMPLES)
            .ok_or_else(|| {
                AudioError::Decode("media too long to decode at once; stream it".into())
            })?;
        let size = (samples * std::mem::size_of::<f32>()) as u64;
        if self.media_bytes + self.stream_bytes() + size > self.config.memory_budget_bytes {
            return Err(AudioError::BudgetExceeded);
        }
        let slot = self
            .media
            .iter()
            .position(|m| matches!(m, MediaSlot::Free))
            .ok_or_else(|| AudioError::Config("all media slots are in use".into()))?;
        let mut decoder = crate::codec::open_decoder_held(bytes, self.opus_gate.as_ref())?;
        decoder.set_lead(format.frames as usize)?;
        self.media_bytes += size;
        self.media[slot] = MediaSlot::Decoding {
            decode: Box::new(WholeDecode {
                decoder,
                samples: Vec::with_capacity(samples),
                channels: format.channels,
                sample_rate: format.sample_rate,
                loop_start,
                bytes: size,
            }),
            name: Some(name.to_string()),
        };
        Ok(MediaId(slot as u32))
    }

    /// Whole decodes still waiting for a browser's WebCodecs (AUD-20). A game that wants every
    /// sound ready before play waits for 0 after loading; a voice of media still decoding waits,
    /// unstarted, and starts from its beginning once the media is in.
    pub fn pending_decodes(&self) -> usize {
        self.media
            .iter()
            .filter(|m| matches!(m, MediaSlot::Decoding { .. }))
            .count()
    }

    /// Takes what WebCodecs has decoded into each whole decode and attaches those that are done.
    /// A decode that fails frees its media and ends its voices, as an unload does.
    fn finish_whole_decodes(&mut self) {
        for slot in 0..self.media.len() {
            let MediaSlot::Decoding { decode, .. } = &mut self.media[slot] else {
                continue;
            };
            let d = &mut **decode;
            let mut scratch = [0.0f32; 4096];
            let result = loop {
                let room = (d.samples.capacity() - d.samples.len()).min(scratch.len());
                let room = room - room % d.channels;
                if room == 0 {
                    break Ok(true);
                }
                match d.decoder.decode(&mut scratch[..room]) {
                    Ok(0) if d.decoder.waiting() => break Ok(false),
                    Ok(0) => break Ok(true),
                    Ok(n) => d.samples.extend_from_slice(&scratch[..n * d.channels]),
                    Err(err) => break Err(err),
                }
            };
            match result {
                Ok(false) => {}
                Ok(true) => {
                    let MediaSlot::Decoding { decode, name } =
                        std::mem::replace(&mut self.media[slot], MediaSlot::Free)
                    else {
                        unreachable!("matched above");
                    };
                    self.media_bytes = self.media_bytes.saturating_sub(decode.bytes);
                    let media = Media::with_loop(
                        &decode.samples,
                        decode.channels,
                        decode.sample_rate,
                        decode.loop_start,
                    )
                    .expect("the header gave 1 or 2 channels and a rate");
                    self.media_bytes += media.bytes();
                    let media = Arc::new(media);
                    self.send(RtCommand::AttachMedia {
                        slot: slot as u32,
                        media: Arc::clone(&media),
                    });
                    self.media[slot] = MediaSlot::Live {
                        media,
                        name,
                        transient: false,
                    };
                    // Its waiting voices start from their beginning now, not from where a
                    // virtual voice's clock would have them.
                    let now = self.now();
                    for v in &mut self.voices {
                        if v.media.0 as usize == slot && v.rt.is_none() && v.music.is_none() {
                            v.clock = now;
                        }
                    }
                }
                Err(err) => {
                    self.decode_failed(err);
                    self.unload_media(MediaId(slot as u32));
                }
            }
        }
    }

    fn decode_failed(&mut self, err: AudioError) {
        self.stats.decode_failures += 1;
        self.last_decode_error = Some(err.to_string());
    }

    /// Has the Opus decoders of media loaded from now on answer as a browser's WebCodecs does,
    /// on later frames (AUD-20): libopus decodes each packet when it is submitted, and it is
    /// handed back only once the returned count lets it out (one packet a unit). For tests of
    /// the browser's paths on native builds.
    #[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
    #[doc(hidden)]
    pub fn answer_opus_later(&mut self) -> Arc<std::sync::atomic::AtomicU64> {
        Arc::clone(self.opus_gate.get_or_insert_with(Arc::default))
    }

    /// Why the last whole decode by a browser's WebCodecs failed, if one has (AUD-20).
    pub fn last_decode_error(&self) -> Option<&str> {
        self.last_decode_error.as_deref()
    }

    /// Runs the stream refills [`AudioEngine::update`] starts on `jobs`, not in the call
    /// itself. While a device plays, a thread of the engine's own refills streams too, so they
    /// play on through slow frames.
    pub fn set_job_system(&mut self, jobs: Option<Arc<euc_kernel::JobSystem>>) {
        self.jobs = jobs;
    }

    fn attach_media(
        &mut self,
        name: Option<&str>,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
        loop_start: usize,
        transient: bool,
    ) -> Result<MediaId, AudioError> {
        let media =
            Media::with_loop(samples, channels, sample_rate, loop_start).ok_or_else(|| {
                AudioError::Config("media must have 1 or 2 channels and a sample rate".into())
            })?;
        self.attach(name, media, transient)
    }

    fn attach(
        &mut self,
        name: Option<&str>,
        media: Media,
        transient: bool,
    ) -> Result<MediaId, AudioError> {
        if self.media_bytes + self.stream_bytes() + media.bytes() > self.config.memory_budget_bytes
        {
            return Err(AudioError::BudgetExceeded);
        }
        let slot = self
            .media
            .iter()
            .position(|m| matches!(m, MediaSlot::Free))
            .ok_or_else(|| AudioError::Config("all media slots are in use".into()))?;
        self.media_bytes += media.bytes();
        let media = Arc::new(media);
        self.send(RtCommand::AttachMedia {
            slot: slot as u32,
            media: Arc::clone(&media),
        });
        self.media[slot] = MediaSlot::Live {
            media,
            name: name.map(str::to_string),
            transient,
        };
        Ok(MediaId(slot as u32))
    }

    /// Stops every voice using the media and frees it once the audio thread lets go.
    pub fn unload_media(&mut self, id: MediaId) {
        if let Some(MediaSlot::Decoding { decode, name }) = self.media.get(id.0 as usize) {
            // Nothing reached the audio thread: the slot is free at once.
            self.media_bytes = self.media_bytes.saturating_sub(decode.bytes);
            if let Some(name) = name
                && self.media_names.get(name) == Some(&id)
            {
                self.media_names.remove(name);
            }
            for v in &mut self.voices {
                if v.media == id {
                    v.finished = true;
                }
            }
            self.media[id.0 as usize] = MediaSlot::Free;
            return;
        }
        let Some(MediaSlot::Live { media, name, .. }) = self.media.get(id.0 as usize) else {
            return;
        };
        self.media_bytes = self.media_bytes.saturating_sub(media.bytes());
        if let Some(name) = name
            && self.media_names.get(name) == Some(&id)
        {
            self.media_names.remove(name);
        }
        for v in &mut self.voices {
            if v.media == id {
                v.finished = true;
            }
        }
        // Slots stay `Busy` until the audio thread reports the voices ended.
        self.media[id.0 as usize] = MediaSlot::Returning;
        self.send(RtCommand::DetachMedia { slot: id.0 });
    }

    pub fn media_named(&self, name: &str) -> Option<MediaId> {
        self.media_names.get(name).copied()
    }

    /// Whether `id` is resident Opus a browser's WebCodecs is still decoding (AUD-20).
    fn decoding(&self, id: MediaId) -> bool {
        matches!(
            self.media.get(id.0 as usize),
            Some(MediaSlot::Decoding { .. })
        )
    }

    fn media_ref(&self, id: MediaId) -> Option<&Arc<Media>> {
        match self.media.get(id.0 as usize) {
            Some(MediaSlot::Live { media, .. }) => Some(media),
            _ => None,
        }
    }

    /// Adds a bank's events. Every media name they use must be loaded first.
    pub fn load_bank(&mut self, bank: &SoundBank) -> Result<BankHandle, AudioError> {
        let mut loaded = Vec::new();
        for event in &bank.events {
            let bus = self.bus_named(&event.bus).ok_or_else(|| {
                AudioError::BankLoad(
                    bank.name.clone(),
                    format!("event {}: no bus named {}", event.name, event.bus),
                )
            })?;
            event.check().map_err(|msg| {
                AudioError::BankLoad(bank.name.clone(), format!("event {}: {msg}", event.name))
            })?;
            let mut nodes = Vec::new();
            self.flatten(&event.root, &mut nodes, 0).map_err(|msg| {
                AudioError::BankLoad(bank.name.clone(), format!("event {}: {msg}", event.name))
            })?;
            let count = nodes.len();
            loaded.push((
                event.id(),
                LoadedEvent {
                    event: event.clone(),
                    bus,
                    nodes,
                    random_last: vec![None; count],
                    sequence_next: vec![0; count],
                    params: event
                        .params
                        .iter()
                        .map(|p| (ParamId::from_name(&p.name), p.clone()))
                        .collect(),
                    bindings: event
                        .bindings
                        .iter()
                        .map(|b| (ParamId::from_name(&b.param), b.clone()))
                        .collect(),
                    last_post_frame: None,
                },
            ));
        }
        let mut ids = Vec::new();
        for (id, event) in loaded {
            self.events.insert(id, event);
            ids.push(id);
        }
        Ok(BankHandle {
            name: bank.name.clone(),
            events: ids,
        })
    }

    /// Removes a bank's events and stops their instances.
    pub fn unload_bank(&mut self, bank: &BankHandle) {
        for id in &bank.events {
            let live: Vec<u64> = self
                .instances
                .iter()
                .filter(|i| i.event == Some(*id))
                .map(|i| i.id)
                .collect();
            for instance in live {
                self.stop(EventInstance(instance), 0);
            }
            self.events.remove(id);
        }
    }

    pub fn has_event(&self, id: SoundEventId) -> bool {
        self.events.contains_key(&id)
    }

    fn flatten(
        &self,
        node: &ContainerNode,
        out: &mut Vec<FlatNode>,
        depth: usize,
    ) -> Result<usize, String> {
        if depth > 32 {
            return Err("containers nest too deep".into());
        }
        let index = out.len();
        out.push(FlatNode::Layer {
            children: Vec::new(),
        });
        let children = |list: &[ContainerNode], out: &mut Vec<FlatNode>| {
            list.iter()
                .map(|c| self.flatten(c, out, depth + 1))
                .collect::<Result<Vec<usize>, String>>()
        };
        let flat = match node {
            ContainerNode::Sample {
                media,
                volume_db,
                pitch_semitones,
                looping,
            } => FlatNode::Sample {
                media: self
                    .media_named(media)
                    .ok_or_else(|| format!("no media named {media}"))?,
                volume_db: *volume_db,
                pitch_semitones: *pitch_semitones,
                looping: *looping,
            },
            ContainerNode::Random {
                children: list,
                avoid_repeat,
                volume_jitter_db,
                pitch_jitter_semitones,
            } => FlatNode::Random {
                children: children(list, out)?,
                avoid_repeat: *avoid_repeat,
                volume_jitter_db: volume_jitter_db.abs(),
                pitch_jitter_semitones: pitch_jitter_semitones.abs(),
            },
            ContainerNode::Sequence { children: list } => FlatNode::Sequence {
                children: children(list, out)?,
            },
            ContainerNode::Layer { children: list } => FlatNode::Layer {
                children: children(list, out)?,
            },
            ContainerNode::Switch {
                group,
                cases,
                default,
            } => {
                let mut flat_cases = Vec::new();
                for (value, child) in cases {
                    flat_cases.push((
                        SwitchId::from_name(value),
                        self.flatten(child, out, depth + 1)?,
                    ));
                }
                let default = match default {
                    Some(child) => Some(self.flatten(child, out, depth + 1)?),
                    None => None,
                };
                FlatNode::Switch {
                    group: SwitchId::from_name(group),
                    cases: flat_cases,
                    default,
                }
            }
            ContainerNode::Blend {
                param,
                children,
                follow_pitch,
            } => FlatNode::Blend {
                param: ParamId::from_name(param),
                children: children
                    .iter()
                    .map(|(at, child)| Ok((*at, self.flatten(child, out, depth + 1)?)))
                    .collect::<Result<_, String>>()?,
                follow_pitch: *follow_pitch,
            },
        };
        out[index] = flat;
        Ok(index)
    }

    // ---------------------------------------------------------------- listener and emitters

    pub fn set_listener(&mut self, pose: ListenerPose) {
        self.listener = pose;
    }

    pub fn listener(&self) -> ListenerPose {
        self.listener
    }

    /// Places an emitter. Events posted on this entity follow it.
    pub fn set_emitter(&mut self, entity: Entity, pose: EmitterPose) {
        self.emitters.insert(entity.to_bits(), pose);
    }

    /// Where an emitter is, when it has been placed.
    pub fn emitter(&self, entity: Entity) -> Option<EmitterPose> {
        self.emitters.get(&entity.to_bits()).copied()
    }

    /// Takes an emitter away, with the switches that were set on it.
    pub fn remove_emitter(&mut self, entity: Entity) {
        let entity = entity.to_bits();
        self.emitters.remove(&entity);
        self.switches.retain(|(e, _), _| *e != Some(entity));
    }

    // ---------------------------------------------------------------- posting

    /// Posts an event on an emitter, or 2D when `emitter` is `None`. Returns
    /// [`EventInstance::NONE`] when the event is unknown or a limit refuses it.
    pub fn post(
        &mut self,
        event: SoundEventId,
        emitter: Option<Entity>,
        params: &[(ParamId, f32)],
    ) -> EventInstance {
        self.try_post(event, emitter, params, None)
            .unwrap_or(EventInstance::NONE)
    }

    /// Like [`AudioEngine::post`], rising from silence over `fade_in_ms` from when it is first heard.
    pub fn post_faded(
        &mut self,
        event: SoundEventId,
        emitter: Option<Entity>,
        params: &[(ParamId, f32)],
        fade_in_ms: u16,
    ) -> EventInstance {
        let id = self.post(event, emitter, params);
        let rate = self.config.sample_rate as f32;
        if let Ok(i) = self.instances.binary_search_by_key(&id.0, |i| i.id)
            && fade_in_ms > 0
        {
            let fade = &mut self.instances[i].fade_in;
            *fade = Ramp::at(0.0);
            set_ramp(fade, 1.0, fade_in_ms, rate);
        }
        id
    }

    /// Posts an event to start on a simulation tick, sample-accurately. The audio clock and the
    /// tick clock both start at zero, at `AudioConfig::tick_hz`.
    pub fn post_at_tick(
        &mut self,
        event: SoundEventId,
        emitter: Option<Entity>,
        tick: u64,
        params: &[(ParamId, f32)],
    ) -> EventInstance {
        let rate = u64::from(self.config.sample_rate);
        let hz = u64::from(self.config.tick_hz.max(1));
        let frame = tick.saturating_mul(rate) / hz;
        self.try_post(event, emitter, params, Some(frame))
            .unwrap_or(EventInstance::NONE)
    }

    /// Like [`AudioEngine::post`], with the reason when nothing plays.
    pub fn try_post(
        &mut self,
        event: SoundEventId,
        emitter: Option<Entity>,
        params: &[(ParamId, f32)],
        start_frame: Option<u64>,
    ) -> Result<EventInstance, AudioError> {
        let now = self.now();
        let emitter = emitter.map(Entity::to_bits);
        let Some(loaded) = self.events.get(&event) else {
            self.stats.posts_refused += 1;
            return Err(AudioError::UnknownEvent(event));
        };
        let limits = loaded.event.limits;
        let cooldown = u64::from(limits.cooldown_ms) * u64::from(self.config.sample_rate) / 1000;
        if let Some(last) = loaded.last_post_frame
            && limits.cooldown_ms > 0
            && now.saturating_sub(last) < cooldown
        {
            self.stats.posts_refused += 1;
            return Err(AudioError::Limited(event));
        }
        // Instance limits come before voices compete.
        let over = |instances: &[Instance], per_emitter: bool, max: u16| -> Option<Vec<u64>> {
            if max == 0 {
                return None;
            }
            let live: Vec<&Instance> = instances
                .iter()
                .filter(|i| i.event == Some(event) && !i.stopping)
                .filter(|i| !per_emitter || i.emitter == emitter)
                .collect();
            if live.len() < usize::from(max) {
                return None;
            }
            Some(match limits.steal {
                StealPolicy::Refuse => Vec::new(),
                StealPolicy::Oldest => live
                    .iter()
                    .min_by_key(|i| (i.posted_frame, i.id))
                    .map(|i| vec![i.id])
                    .unwrap_or_default(),
                StealPolicy::Quietest => live
                    .iter()
                    .min_by(|a, b| {
                        a.audibility
                            .partial_cmp(&b.audibility)
                            .unwrap_or(std::cmp::Ordering::Equal)
                            .then(a.id.cmp(&b.id))
                    })
                    .map(|i| vec![i.id])
                    .unwrap_or_default(),
            })
        };
        let mut steal = Vec::new();
        for (per_emitter, max) in [(false, limits.max_instances), (true, limits.per_emitter)] {
            if per_emitter && emitter.is_none() {
                continue;
            }
            if let Some(victims) = over(&self.instances, per_emitter, max) {
                if victims.is_empty() {
                    self.stats.posts_refused += 1;
                    return Err(AudioError::Limited(event));
                }
                steal.extend(victims);
            }
        }
        for victim in steal {
            self.stop(EventInstance(victim), STEAL_FADE_MS as u16);
        }
        // A 3D event's distance picks its band and, far away, how late it starts.
        let distance = match (
            self.events.get(&event).map(|l| l.event.spatial),
            emitter.and_then(|e| self.emitters.get(&e)),
        ) {
            (Some(SpatialMode::ThreeD { .. }), Some(pose)) => {
                Some(pose.position.relative_to(self.listener.position).length())
            }
            _ => None,
        };
        let mut start_frame = start_frame;
        let mut posted_at = start_frame.is_none().then(Instant::now);
        if let (Some(d), Some(e)) = (distance, emitter) {
            if let Some(bands) = &self.distance_bands {
                self.switches.insert((Some(e), bands.group), bands.band(d));
            }
            let delay_ms = speed_of_sound_delay_ms(d, self.settings.speed_of_sound_cap_ms);
            if delay_ms > 0.0 {
                let frames = (delay_ms * self.config.sample_rate as f32 / 1000.0) as u64;
                start_frame = Some(start_frame.unwrap_or(0).max(now + frames));
                posted_at = None;
            }
        }
        // Pick what plays.
        let mut picks = Vec::new();
        self.pick(event, 0, emitter, (0.0, 0.0), &mut Vec::new(), &mut picks);
        let Some(loaded) = self.events.get_mut(&event) else {
            return Err(AudioError::UnknownEvent(event));
        };
        loaded.last_post_frame = Some(now);
        let bus = loaded.bus;
        let priority = loaded.event.priority;
        let caption = loaded.event.caption.clone();
        let spatial = loaded.event.spatial;
        let id = self.next_instance;
        self.next_instance += 1;
        let mut instance_params: Vec<(ParamId, Ramp)> = Vec::new();
        for (param, value) in params {
            if value.is_finite() {
                instance_params.push((*param, Ramp::at(*value)));
            }
        }
        self.instances.push(Instance {
            id,
            event: Some(event),
            emitter,
            params: instance_params,
            fade_in: Ramp::at(1.0),
            begins: start_frame.unwrap_or(0),
            posted_frame: now,
            stopping: false,
            audibility: 0.0,
        });
        for pick in picks {
            self.add_voice(GameVoice {
                key: 0,
                instance: id,
                event: Some(event),
                emitter,
                media: pick.media,
                bus,
                priority,
                gain: db_to_gain(pick.volume_db),
                pitch: semitones(pick.pitch_semitones),
                pan: 0.0,
                looping: pick.looping,
                position: 0.0,
                clock: now.max(start_frame.unwrap_or(0)),
                waits: Waits::First,
                start_frame: start_frame.unwrap_or(0),
                rt: None,
                demoting: false,
                stopping: false,
                finished: false,
                resumed: false,
                doppler: 1.0,
                audibility: 0.0,
                sent: None,
                hrtf_sent: None,
                posted_at,
                stream: None,
                music: None,
                blends: pick.blends,
            });
        }
        if let Some((key, importance)) = caption {
            let direction = match (spatial, emitter.and_then(|e| self.emitters.get(&e))) {
                (SpatialMode::ThreeD { .. }, Some(pose)) => {
                    let local = self
                        .listener
                        .to_local(pose.position.relative_to(self.listener.position));
                    let flat = Vec2::new(local.x, local.z);
                    Some(flat.normalize_or_zero())
                }
                _ => None,
            };
            self.captions.push(CaptionCue {
                caption: key,
                direction,
                importance,
            });
        }
        Ok(EventInstance(id))
    }

    fn pick(
        &mut self,
        event: SoundEventId,
        node: usize,
        emitter: Option<u64>,
        (volume_db, pitch): (f32, f32),
        blends: &mut Vec<BlendStage>,
        out: &mut Vec<Pick>,
    ) {
        enum Next {
            Done,
            Blend(Vec<(BlendStage, usize)>),
            One(usize, f32, f32),
            Many(Vec<usize>),
        }
        let next = {
            let Some(loaded) = self.events.get_mut(&event) else {
                return;
            };
            match loaded.nodes.get(node) {
                None => Next::Done,
                Some(FlatNode::Sample {
                    media,
                    volume_db: v,
                    pitch_semitones: p,
                    looping,
                }) => {
                    out.push(Pick {
                        media: *media,
                        volume_db: volume_db + v,
                        pitch_semitones: pitch + p,
                        looping: *looping,
                        blends: blends.clone(),
                    });
                    Next::Done
                }
                Some(FlatNode::Random {
                    children,
                    avoid_repeat,
                    volume_jitter_db,
                    pitch_jitter_semitones,
                }) => {
                    if children.is_empty() {
                        Next::Done
                    } else {
                        let n = children.len() as u32;
                        let last = loaded.random_last[node];
                        let choice = match last {
                            Some(last) if *avoid_repeat && n > 1 => {
                                let r = self.rng.range_u32(0..n - 1) as usize;
                                if r >= last {
                                    r + 1
                                } else {
                                    r
                                }
                            }
                            _ => self.rng.range_u32(0..n) as usize,
                        };
                        loaded.random_last[node] = Some(choice);
                        let jv = (self.rng.f32() * 2.0 - 1.0) * volume_jitter_db;
                        let jp = (self.rng.f32() * 2.0 - 1.0) * pitch_jitter_semitones;
                        Next::One(children[choice], jv, jp)
                    }
                }
                Some(FlatNode::Sequence { children }) => {
                    if children.is_empty() {
                        Next::Done
                    } else {
                        let i = loaded.sequence_next[node] % children.len();
                        loaded.sequence_next[node] = i + 1;
                        Next::One(children[i], 0.0, 0.0)
                    }
                }
                Some(FlatNode::Layer { children }) => Next::Many(children.clone()),
                Some(FlatNode::Switch {
                    group,
                    cases,
                    default,
                }) => {
                    let value = self
                        .switches
                        .get(&(emitter, *group))
                        .or_else(|| self.switches.get(&(None, *group)));
                    let chosen = value
                        .and_then(|v| cases.iter().find(|(c, _)| c == v).map(|(_, n)| *n))
                        .or(*default);
                    match chosen {
                        Some(n) => Next::One(n, 0.0, 0.0),
                        None => Next::Done,
                    }
                }
                Some(FlatNode::Blend {
                    param,
                    children,
                    follow_pitch,
                }) => {
                    let desc = loaded.params.iter().find(|(p, _)| p == param);
                    let place = |i: usize| children.get(i).map(|(at, _)| *at);
                    let stage = |(i, (at, child)): (usize, &(f32, usize))| {
                        let stage = BlendStage {
                            param: *param,
                            default: desc.map_or(0.0, |(_, desc)| desc.default),
                            at: *at,
                            below: i.checked_sub(1).and_then(place),
                            above: place(i + 1),
                            follow_pitch: *follow_pitch,
                        };
                        (stage, *child)
                    };
                    Next::Blend(children.iter().enumerate().map(stage).collect())
                }
            }
        };
        match next {
            Next::Done => {}
            Next::One(child, v, p) => self.pick(
                event,
                child,
                emitter,
                (volume_db + v, pitch + p),
                blends,
                out,
            ),
            Next::Many(children) => {
                for child in children {
                    self.pick(event, child, emitter, (volume_db, pitch), blends, out);
                }
            }
            Next::Blend(children) => {
                for (stage, child) in children {
                    blends.push(stage);
                    self.pick(event, child, emitter, (volume_db, pitch), blends, out);
                    blends.pop();
                }
            }
        }
    }

    fn add_voice(&mut self, mut voice: GameVoice) {
        let max = self.config.max_virtual_voices.max(1) as usize;
        let live = self.voices.iter().filter(|v| !v.finished).count();
        if live >= max {
            // Drop the least audible virtual voice to make room, unless the new one matters less.
            let weight = voice.priority.weight();
            let victim = self
                .voices
                .iter()
                .enumerate()
                .filter(|(_, v)| !v.finished && v.rt.is_none())
                .min_by(|(_, a), (_, b)| {
                    a.audibility
                        .partial_cmp(&b.audibility)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then(a.key.cmp(&b.key))
                })
                .map(|(i, v)| (i, v.audibility));
            match victim {
                Some((i, audibility)) if audibility < weight => {
                    self.voices[i].finished = true;
                }
                _ => {
                    self.stats.voices_dropped += 1;
                    return;
                }
            }
            self.stats.voices_dropped += 1;
        }
        voice.key = self.next_voice;
        self.next_voice += 1;
        self.voices.push(voice);
    }

    /// Plays interleaved mono PCM on `bus` at linear `volume`, 2D. The samples are copied into
    /// new media that is freed when the voice ends. Prefer `load_media` and events.
    pub fn play(
        &mut self,
        samples: &[f32],
        bus: BusId,
        volume: f32,
    ) -> Result<EventInstance, AudioError> {
        self.bus(bus)?;
        let rate = self.config.sample_rate;
        let media = self.attach_media(None, samples, 1, rate, 0, true)?;
        let options = PlayOptions {
            volume,
            ..PlayOptions::default()
        };
        Ok(self.start_2d(media, bus, &options))
    }

    /// Plays loaded media on `bus` at linear `volume`, 2D, looping when `looping` (from the
    /// media's loop point). Stop it with [`AudioEngine::stop`].
    pub fn play_media(
        &mut self,
        media: MediaId,
        bus: BusId,
        volume: f32,
        looping: bool,
    ) -> Result<EventInstance, AudioError> {
        self.play_media_with(
            media,
            bus,
            &PlayOptions {
                volume,
                looping,
                ..PlayOptions::default()
            },
        )
    }

    /// Plays loaded media on `bus`, 2D, with a volume, a pan across the front pair and a pitch
    /// (AUD-13): a sound made in code, placed left or right of the screen and varied in pitch
    /// without an event. For a sound that should follow a moving source, load the media under a
    /// name and post a bank event on an emitter instead.
    pub fn play_media_with(
        &mut self,
        media: MediaId,
        bus: BusId,
        options: &PlayOptions,
    ) -> Result<EventInstance, AudioError> {
        self.bus(bus)?;
        if self.media_ref(media).is_none() && !self.decoding(media) {
            return Err(AudioError::Config(format!("no media {}", media.0)));
        }
        Ok(self.start_2d(media, bus, options))
    }

    fn start_2d(&mut self, media: MediaId, bus: BusId, options: &PlayOptions) -> EventInstance {
        let finite = |v: f32, or: f32| if v.is_finite() { v } else { or };
        let (volume, looping) = (options.volume, options.looping);
        let pan = finite(options.pan, 0.0).clamp(-1.0, 1.0);
        let pitch = finite(options.pitch, 1.0).clamp(1.0 / 16.0, 16.0);
        let id = self.next_instance;
        self.next_instance += 1;
        let now = self.now();
        self.instances.push(Instance {
            id,
            event: None,
            emitter: None,
            params: Vec::new(),
            fade_in: Ramp::at(1.0),
            begins: 0,
            posted_frame: now,
            stopping: false,
            audibility: 0.0,
        });
        self.add_voice(GameVoice {
            key: 0,
            instance: id,
            event: None,
            emitter: None,
            media,
            bus,
            priority: VoicePriority::Normal,
            gain: if volume.is_finite() { volume } else { 0.0 },
            pitch,
            pan,
            looping,
            position: 0.0,
            clock: now,
            waits: Waits::First,
            start_frame: 0,
            rt: None,
            demoting: false,
            stopping: false,
            finished: false,
            resumed: false,
            doppler: 1.0,
            audibility: 0.0,
            sent: None,
            hrtf_sent: None,
            posted_at: Some(Instant::now()),
            stream: None,
            music: None,
            blends: Vec::new(),
        });
        EventInstance(id)
    }

    /// Stops an instance, fading over `fade_ms` (0 stops at once).
    pub fn stop(&mut self, instance: EventInstance, fade_ms: u16) {
        let fade = u32::from(fade_ms) * self.config.sample_rate / 1000;
        let mut stops = Vec::new();
        for v in &mut self.voices {
            if v.instance != instance.0 || v.finished || v.stopping {
                continue;
            }
            v.stopping = true;
            match v.rt {
                Some((slot, generation)) => stops.push((slot, generation)),
                None => v.finished = true,
            }
        }
        for (slot, generation) in stops {
            self.send(RtCommand::Stop {
                voice: slot,
                generation,
                fade_frames: fade,
            });
        }
        if let Some(i) = self.instances.iter_mut().find(|i| i.id == instance.0) {
            i.stopping = true;
        }
    }

    /// Whether any voice of the instance is still playing or waiting to.
    pub fn is_playing(&self, instance: EventInstance) -> bool {
        self.voices
            .iter()
            .any(|v| v.instance == instance.0 && !v.finished)
    }

    /// Sets an instance parameter, reaching `value` over `interp_ms`.
    pub fn set_param(
        &mut self,
        instance: EventInstance,
        param: ParamId,
        value: f32,
        interp_ms: u16,
    ) {
        if !value.is_finite() {
            return;
        }
        let rate = self.config.sample_rate as f32;
        let Some(i) = self.instances.iter_mut().find(|i| i.id == instance.0) else {
            return;
        };
        match i.params.iter_mut().find(|(p, _)| *p == param) {
            Some((_, ramp)) => set_ramp(ramp, value, interp_ms, rate),
            None => i.params.push((param, Ramp::at(value))),
        }
    }

    /// Sets a global parameter, read by every event and bus bound to it.
    pub fn set_global_param(&mut self, param: ParamId, value: f32) {
        self.set_global_param_over(param, value, 0);
    }

    /// Sets a global parameter, reaching `value` over `interp_ms`.
    pub fn set_global_param_over(&mut self, param: ParamId, value: f32, interp_ms: u16) {
        if !value.is_finite() {
            return;
        }
        let rate = self.config.sample_rate as f32;
        match self.globals.get_mut(&param) {
            Some(ramp) => set_ramp(ramp, value, interp_ms, rate),
            None => {
                self.globals.insert(param, Ramp::at(value));
            }
        }
    }

    pub fn global_param(&self, param: ParamId) -> Option<f32> {
        self.globals.get(&param).map(|r| r.value)
    }

    /// Sets a switch for one emitter, or globally when `emitter` is `None`.
    pub fn set_switch(&mut self, emitter: Option<Entity>, group: SwitchId, value: SwitchId) {
        self.switches
            .insert((emitter.map(Entity::to_bits), group), value);
    }

    /// Distance bands for 3D events: each post sets its emitter's band switch from the
    /// distance. `None` turns them off.
    pub fn set_distance_bands(&mut self, bands: Option<DistanceBands>) {
        self.distance_bands = bands;
    }

    /// Adds a duck rule: `target` ducks while anything plays on `trigger`.
    pub fn add_duck(&mut self, rule: DuckRule) -> Result<(), AudioError> {
        self.bus(rule.trigger)?;
        self.bus(rule.target)?;
        self.ducks.push((rule, 0.0));
        Ok(())
    }

    /// Removes every duck rule.
    pub fn clear_ducks(&mut self) {
        self.ducks.clear();
    }

    /// The ducking `bus` takes now, in dB (after the competitive cap).
    pub fn duck_db(&self, bus: BusId) -> f32 {
        let total = self
            .ducks
            .iter()
            .filter(|(r, _)| r.target == bus)
            .map(|(_, d)| *d)
            .sum::<f32>();
        capped_duck_db(total, self.settings.competitive)
    }

    /// The game's acoustic queries for direct-path occlusion (a raycast callback is one). Each
    /// emitter of a playing 3D voice gets five rays every `1 / snd.occlusion_rate_hz` seconds.
    pub fn set_acoustics(&mut self, query: Option<Box<dyn AcousticQuery + Send>>) {
        self.acoustics = query;
        if self.acoustics.is_none() {
            self.occlusion.clear();
        }
    }

    /// Times occlusion rounds with `timer` instead of the wall clock: each call returns a time
    /// in seconds, and a round's cost is the difference between the calls either side of its
    /// queries. The ray budget halves after a round over [`OCCLUSION_HARD_LIMIT_S`] and doubles
    /// back after one within [`OCCLUSION_TARGET_S`] (AUD-16). For tests and replays that must
    /// not depend on the machine: a timer that always returns the same time keeps the full
    /// budget. `None` goes back to the wall clock, which stays the safety valve in a game.
    pub fn set_occlusion_timer(&mut self, timer: Option<OcclusionTimer>) {
        self.occlusion_timer = timer;
    }

    /// The occlusion an emitter has now, when it has been cast.
    pub fn occlusion(&self, emitter: Entity) -> Option<OcclusionResult> {
        self.occlusion.get(&emitter.to_bits()).map(|(now, _)| *now)
    }

    /// The `euc.audio.event_to_device` latency marker: from a post to its first sample at the
    /// device, over the posts that started at once.
    pub fn latency_marker(&self) -> LatencyMarker {
        self.latency
    }

    /// Captions of events started since the last drain.
    pub fn drain_captions(&mut self, out: &mut Vec<CaptionCue>) {
        out.append(&mut self.captions);
    }

    // ---------------------------------------------------------------- settings

    /// Applies mixer settings (volumes, mono, night mode, mute when unfocused).
    pub fn set_mix_settings(&mut self, settings: MixSettings) {
        self.settings = settings;
    }

    pub fn mix_settings(&self) -> &MixSettings {
        &self.settings
    }

    /// Tells the engine whether the game window has focus, for `snd.mute_unfocused`.
    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    // ---------------------------------------------------------------- music

    /// Loads the game's music, replacing any loaded before (which stops). Every media name it
    /// uses must be loaded first. The layers play on the bus [`MUSIC_SCORE_BUS`] and the
    /// stingers on [`MUSIC_STINGER_BUS`], both under `music`, so the player's music volume and
    /// anything the game puts on `music` apply to both.
    pub fn load_music(&mut self, set: &MusicSet) -> Result<(), AudioError> {
        set.validate()?;
        for name in set.media() {
            if self.media_named(&name).is_none() {
                return Err(AudioError::BankLoad(
                    set.name.clone(),
                    format!("no media named {name}"),
                ));
            }
        }
        if self.music_buses.is_none() {
            let parent = self.bus_named("music");
            let bus = |engine: &mut Self, name: &str| match engine.bus_named(name) {
                Some(bus) => Ok(bus),
                None => engine.add_named_bus(name, parent, 0.0),
            };
            let score = bus(self, MUSIC_SCORE_BUS)?;
            let stinger = bus(self, MUSIC_STINGER_BUS)?;
            self.music_buses = Some((score, stinger));
        }
        self.unload_music();
        self.music.load(set);
        Ok(())
    }

    /// Stops the music with a short fade and forgets the loaded set.
    pub fn unload_music(&mut self) {
        let playing: Vec<u64> = self
            .voices
            .iter()
            .filter(|v| v.music.is_some())
            .map(|v| v.instance)
            .collect();
        for instance in playing {
            self.stop(EventInstance(instance), MUSIC_UNLOAD_FADE_MS);
        }
        self.music.unload();
    }

    /// The music: which state plays, and where in the bar it is.
    pub fn music(&self) -> &MusicState {
        &self.music
    }

    /// The music, to request states, set the intensity and play stingers. Requests take effect
    /// from the next [`AudioEngine::update`].
    pub fn music_mut(&mut self) -> &mut MusicState {
        &mut self.music
    }

    fn update_music(&mut self, now: u64, elapsed: u64) {
        let Some((score, stinger)) = self.music_buses else {
            return;
        };
        let mut music = std::mem::take(&mut self.music);
        let rate = self.config.sample_rate;
        // What is asked to happen sooner than this may reach the audio thread too late.
        let margin = 2 * u64::from(self.config.buffer_frames.max(1));
        let mut actions = Vec::new();
        let duck_db = music.advance(
            now,
            elapsed,
            rate,
            margin,
            &|name| self.media_seconds(name),
            &mut actions,
        );
        self.music = music;
        for action in actions {
            match action {
                Action::Start {
                    key,
                    media,
                    volume,
                    start_frame,
                    level,
                    over,
                } => {
                    if let Some(media) = self.media_named(&media) {
                        let bus = if over { stinger } else { score };
                        self.start_music(media, bus, volume, start_frame, (key, level));
                    }
                }
                Action::Level { key, level } => {
                    let voice = self
                        .voices
                        .iter_mut()
                        .find(|v| v.music.is_some_and(|(k, _)| k == key));
                    if let Some(v) = voice {
                        v.music = Some((key, level));
                        if let Some((voice, generation)) = v.rt {
                            self.send(RtCommand::Level {
                                voice,
                                generation,
                                level,
                            });
                        }
                    }
                }
                Action::Stop { key } => {
                    let voice = self
                        .voices
                        .iter()
                        .find(|v| v.music.is_some_and(|(k, _)| k == key));
                    if let Some(instance) = voice.map(|v| v.instance) {
                        self.stop(EventInstance(instance), 0);
                    }
                }
            }
        }
        self.buses[score.0 as usize].volume_db = -duck_db;
    }

    fn start_music(
        &mut self,
        media: MediaId,
        bus: BusId,
        volume: f32,
        start_frame: u64,
        music: (u64, Level),
    ) {
        let options = PlayOptions {
            volume,
            ..PlayOptions::default()
        };
        let instance = self.start_2d(media, bus, &options);
        if let Some(v) = self.voices.iter_mut().find(|v| v.instance == instance.0) {
            v.priority = VoicePriority::Critical;
            v.start_frame = start_frame;
            v.clock = start_frame;
            v.posted_at = None;
            v.music = Some(music);
        }
    }

    /// How long loaded media lasts.
    fn media_seconds(&self, name: &str) -> Option<f64> {
        let (frames, rate) = match self.media.get(self.media_named(name)?.0 as usize)? {
            MediaSlot::Live { media, .. } => (media.frames() as f64, media.sample_rate()),
            MediaSlot::Decoding { decode, .. } => {
                let samples = decode.bytes as usize / std::mem::size_of::<f32>();
                ((samples / decode.channels) as f64, decode.sample_rate)
            }
            MediaSlot::Free | MediaSlot::Returning => return None,
        };
        Some(frames / f64::from(rate))
    }

    // ---------------------------------------------------------------- frame update

    fn now(&self) -> u64 {
        self.shared.frames.load(Ordering::Acquire)
    }

    fn send(&mut self, command: RtCommand) {
        if !self.overflow.is_empty() {
            self.overflow.push(command);
            return;
        }
        if let Err(command) = self.tx.push(command) {
            self.overflow.push(command);
        }
    }

    fn flush_overflow(&mut self) {
        if self.overflow.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.overflow);
        let mut iter = pending.into_iter();
        for command in iter.by_ref() {
            if let Err(command) = self.tx.push(command) {
                self.overflow.push(command);
                break;
            }
        }
        self.overflow.extend(iter);
    }

    /// Once a frame: reads what the audio thread reported, spatialises voices, picks the real
    /// ones, and sends the audio thread its commands.
    pub fn update(&mut self) {
        self.follow_output();
        let now = self.now();
        let elapsed = now.saturating_sub(self.last_frame);
        self.last_frame = now;
        self.flush_overflow();
        self.read_events();
        self.finish_whole_decodes();
        for ramp in self.globals.values_mut() {
            ramp.advance(elapsed);
        }
        for instance in &mut self.instances {
            let heard = now.saturating_sub(instance.begins).min(elapsed);
            instance.fade_in.advance(heard);
            for (_, ramp) in &mut instance.params {
                ramp.advance(elapsed);
            }
        }
        self.update_music(now, elapsed);
        let chain = self.update_buses(elapsed);
        self.update_master();
        self.update_occlusion(elapsed);
        self.update_voices(now, elapsed, &chain);
        self.collect_finished();
        self.refill_streams();
    }

    /// A stream that starts at least this many frames from now may be filled later.
    fn first_fill_lead(&self) -> u64 {
        u64::from(self.config.sample_rate) / 10
    }

    #[cfg(test)]
    pub(crate) fn first_feed(&self) -> Option<Arc<StreamFeed>> {
        self.voices.iter().find_map(|v| v.stream.clone())
    }

    /// Queues a refill for every stream that has fallen behind, unless the engine's own thread
    /// refills them: a job waiting behind a long one would keep that thread from it (AUD-31).
    fn refill_streams(&mut self) {
        if self.refiller.is_some() {
            return;
        }
        let now = self.now();
        let mut first_fills = 0;
        for v in &self.voices {
            let Some(feed) = &v.stream else { continue };
            // The layers of a piece of music open together, ahead of time. On the game thread
            // their first fills take turns, one an update, rather than all land on one frame.
            let ahead = v.music.is_some() && v.start_frame > now + self.first_fill_lead();
            if ahead && self.jobs.is_none() && first_fills > 0 {
                continue;
            }
            if !feed.claim_refill() {
                continue;
            }
            first_fills += u32::from(ahead);
            match &self.jobs {
                Some(jobs) => {
                    let feed = Arc::clone(feed);
                    jobs.spawn(
                        euc_kernel::JobDesc {
                            name: "euc.audio.stream_decode",
                            priority: euc_kernel::TaskPriority::High,
                            // Charged to the audio budget once the kernel charges a job's
                            // allocations to its tag (MEM-13).
                            tag: euc_memory::MemTag::Audio,
                        },
                        move || feed.refill(),
                    );
                }
                None => feed.refill(),
            }
        }
    }

    fn read_events(&mut self) {
        let now = self.now();
        while let Some(event) = self.rx.pop() {
            match event {
                RtEvent::VoiceEnded {
                    voice,
                    generation,
                    cursor,
                    natural,
                    stream,
                } => {
                    // Freed here, on the game thread.
                    drop(stream);
                    let slot = voice as usize;
                    if self.rt_generation.get(slot) != Some(&generation) {
                        continue;
                    }
                    if let Some(RtSlot::Busy(key)) = self.rt_slots.get(slot).copied() {
                        self.rt_slots[slot] = RtSlot::Free;
                        if let Some(v) = self.voices.iter_mut().find(|v| v.key == key) {
                            v.rt = None;
                            v.sent = None;
                            v.stream = None;
                            if natural || v.stopping {
                                v.finished = true;
                            } else {
                                // Demoted: carry on virtually from where it stopped.
                                v.demoting = false;
                                v.resumed = true;
                                v.position = cursor;
                                v.clock = now;
                                if v.music.is_some() {
                                    // Counted from its start again, so it stays in time.
                                    v.position = 0.0;
                                    v.clock = v.start_frame;
                                }
                            }
                        }
                    }
                }
                RtEvent::VoiceStarted {
                    voice,
                    generation,
                    callback_at,
                    offset,
                    frames,
                } => {
                    let slot = voice as usize;
                    if self.rt_generation.get(slot) != Some(&generation) {
                        continue;
                    }
                    let Some(RtSlot::Busy(key)) = self.rt_slots.get(slot).copied() else {
                        continue;
                    };
                    let rate = self.config.sample_rate.max(1) as f32;
                    if let Some(posted) = self
                        .voices
                        .iter_mut()
                        .find(|v| v.key == key)
                        .and_then(|v| v.posted_at.take())
                    {
                        // The sample reaches the device about one buffer after its callback,
                        // plus its place in the buffer.
                        let waited = callback_at.saturating_duration_since(posted).as_secs_f32();
                        let queued = (frames + offset) as f32 / rate;
                        self.latency.record((waited + queued) * 1000.0);
                    }
                }
                RtEvent::StreamReturned(stream) => drop(stream),
                RtEvent::EchoLineReturned(line) => drop(line),
                RtEvent::MediaDetached { slot, media } => {
                    drop(media);
                    if let Some(entry) = self.media.get_mut(slot as usize)
                        && matches!(entry, MediaSlot::Returning)
                    {
                        *entry = MediaSlot::Free;
                    }
                }
            }
        }
    }

    fn param_for(&self, instance: Option<&Instance>, param: ParamId, default: f32) -> f32 {
        instance
            .and_then(|i| i.params.iter().find(|(p, _)| *p == param))
            .map(|(_, r)| r.value)
            .or_else(|| self.globals.get(&param).map(|r| r.value))
            .unwrap_or(default)
    }

    /// Sends bus gains and filters; returns each bus's gain times its parents'.
    fn update_buses(&mut self, elapsed: u64) -> Vec<f32> {
        let mut chain = vec![1.0f32; self.buses.len()];
        let rate = self.config.sample_rate as f32;
        // Ducking: a bus is busy while a voice plays on it or on a bus under it.
        if !self.ducks.is_empty() {
            let mut busy = vec![false; self.buses.len()];
            for v in self.voices.iter().filter(|v| !v.finished && !v.stopping) {
                let mut bus = Some(v.bus);
                while let Some(b) = bus {
                    let Some(slot) = busy.get_mut(b.0 as usize) else {
                        break;
                    };
                    if *slot {
                        break;
                    }
                    *slot = true;
                    bus = self.buses.get(b.0 as usize).and_then(|x| x.parent);
                }
            }
            let seconds = elapsed as f32 / rate;
            for (rule, now) in &mut self.ducks {
                let busy = busy.get(rule.trigger.0 as usize).copied().unwrap_or(false);
                let target = if busy { rule.depth_db.max(0.0) } else { 0.0 };
                let ms = if target > *now {
                    rule.attack_ms
                } else {
                    rule.release_ms
                };
                let step = if ms <= 0.0 {
                    f32::INFINITY
                } else {
                    rule.depth_db.abs().max(1e-3) * seconds * 1000.0 / ms
                };
                *now += (target - *now).clamp(-step, step);
            }
        }
        let ducked: Vec<f32> = (0..self.buses.len())
            .map(|i| self.duck_db(BusId(i as u32)))
            .collect();
        let mut commands = Vec::new();
        for i in 0..self.buses.len() {
            let bus = &self.buses[i];
            let state = &self.bus_state[i];
            let mut db = bus.volume_db - ducked[i];
            if let Some(setting) = self.settings.bus_db.get(i) {
                db += setting;
            }
            let mut cutoff: Option<f32> = None;
            for (param, target, curve) in &state.bindings {
                let value = self.globals.get(param).map(|r| r.value).unwrap_or(0.0);
                let out = crate::event::piecewise(curve, value, 0.0);
                match target {
                    ParamTarget::VolumeDb => db += out,
                    ParamTarget::LowpassHz => cutoff = Some(cutoff.map_or(out, |c| c.min(out))),
                    ParamTarget::PitchSemitones => {}
                }
            }
            let gain = db_to_gain(db);
            let lowpass = cutoff.map_or(1.0, |hz| one_pole(hz, rate));
            let parent = bus.parent.map(|p| p.0 as usize).unwrap_or(0);
            chain[i] = if i == 0 {
                gain
            } else {
                gain * chain[parent.min(i)]
            };
            if state.sent != Some((gain, lowpass)) {
                commands.push((i, parent, gain, lowpass));
            }
        }
        for (i, parent, gain, lowpass) in commands {
            self.bus_state[i].sent = Some((gain, lowpass));
            self.send(RtCommand::Bus {
                bus: i as u32,
                parent: parent as u32,
                gain,
                lowpass,
            });
        }
        chain
    }

    fn update_master(&mut self) {
        let muted = self.settings.mute_unfocused && !self.focused;
        let state = (self.settings.mono, self.settings.night, muted);
        if self.master_sent != Some(state) {
            self.master_sent = Some(state);
            self.send(RtCommand::Master {
                mono: state.0,
                night: state.1,
                muted: state.2,
            });
        }
    }

    /// Casts occlusion rays for the emitters of playing 3D voices when they are due, and moves
    /// each emitter's occlusion toward its last result over about 50 ms.
    fn update_occlusion(&mut self, elapsed: u64) {
        if self.acoustics.is_none() {
            return;
        }
        let rate = self.config.sample_rate as f32;
        let smooth = (elapsed as f32 / (0.05 * rate)).clamp(0.0, 1.0);
        let period = (rate / self.settings.occlusion_rate_hz.clamp(5, 60) as f32) as u64;
        self.occlusion_due = self.occlusion_due.saturating_sub(elapsed);
        let mut emitters: Vec<u64> = self
            .voices
            .iter()
            .filter(|v| !v.finished)
            .filter(|v| {
                v.event
                    .and_then(|e| self.events.get(&e))
                    .is_some_and(|l| matches!(l.event.spatial, SpatialMode::ThreeD { .. }))
            })
            .filter_map(|v| v.emitter)
            .collect();
        emitters.sort_unstable();
        emitters.dedup();
        self.occlusion
            .retain(|e, _| emitters.binary_search(e).is_ok());
        if self.occlusion_due == 0 && !emitters.is_empty() {
            self.occlusion_due = period.max(1);
            let listener = self.listener.position;
            // At most the budget's emitters a round, taking turns (AUD-16): the ones skipped
            // keep their last result until their turn comes.
            let turn = self.occlusion_budget.emitters().min(emitters.len());
            let start = self.occlusion_cursor % emitters.len();
            self.occlusion_cursor = (start + turn) % emitters.len();
            let mut rays = Vec::with_capacity(turn * RAYS_PER_EMITTER);
            let mut cast = Vec::with_capacity(turn);
            for e in emitters.iter().cycle().skip(start).take(turn) {
                if let Some(pose) = self.emitters.get(e) {
                    rays.extend(occlusion_rays(
                        listener,
                        pose.position,
                        Entity::from_bits(*e),
                    ));
                    cast.push(*e);
                }
            }
            let mut results = vec![OcclusionResult::CLEAR; rays.len()];
            if let Some(query) = self.acoustics.as_mut() {
                let elapsed = match self.occlusion_timer.as_mut() {
                    Some(timer) => {
                        let started = timer();
                        query.occlusion_batch(&rays, &mut results);
                        timer() - started
                    }
                    None => {
                        let started = Instant::now();
                        query.occlusion_batch(&rays, &mut results);
                        started.elapsed().as_secs_f64()
                    }
                };
                self.occlusion_budget.after_job(elapsed);
            }
            self.stats.occlusion_rays += rays.len() as u64;
            self.stats.occlusion_ray_budget = self.occlusion_budget.rays() as u64;
            for (e, chunk) in cast.iter().zip(results.chunks(RAYS_PER_EMITTER)) {
                let target = combine_rays(chunk);
                // A new emitter starts where its first cast says.
                let entry = self.occlusion.entry(*e).or_insert((target, target));
                entry.1 = target;
            }
        }
        for (now, target) in self.occlusion.values_mut() {
            now.transmission += (target.transmission - now.transmission) * smooth;
            now.lowpass_hz += (target.lowpass_hz - now.lowpass_hz) * smooth;
            now.hits = target.hits;
        }
    }

    fn mix_for(&self, v: &GameVoice, chain: &[f32], elapsed: u64) -> Option<VoiceMix> {
        let media = self.media_ref(v.media)?;
        let loaded = v.event.and_then(|e| self.events.get(&e));
        // They are in the order of their ids.
        let instance = self.instances.binary_search_by_key(&v.instance, |i| i.id);
        let instance = instance.ok().map(|i| &self.instances[i]);
        let rate = self.config.sample_rate as f32;
        let mut gains: GainMatrix = [[0.0; MAX_CHANNELS]; 2];
        let (mut heard, mut blended) = (1.0, v.pitch);
        for stage in &v.blends {
            let value = self.param_for(instance, stage.param, stage.default);
            heard *= stage.gain(value);
            blended *= stage.pitch(value);
        }
        if heard == 0.0 {
            // Out of hearing it only keeps time, and no priority gives it a voice.
            let doppler = match (loaded, v.emitter.and_then(|e| self.emitters.get(&e))) {
                (Some(loaded), Some(pose)) => {
                    let rel = pose.position.relative_to(self.listener.position);
                    let amount = loaded.event.doppler;
                    doppler_pitch(rel, self.listener.velocity, pose.velocity, amount)
                }
                _ => 1.0,
            };
            let step = blended * doppler * self.speed_on(v.bus);
            return Some(VoiceMix {
                gains,
                step: f64::from(step) * f64::from(media.sample_rate()) / f64::from(rate),
                lowpass: 1.0,
                audibility: 0.0,
                blended_out: true,
                doppler,
                hrtf: None,
            });
        }
        let mut gain = v.gain * heard * instance.map_or(1.0, |i| i.fade_in.value);
        let mut pitch_st = 0.0;
        let mut cutoff: Option<f32> = None;
        let mut doppler_target = 1.0;
        let mut ears: Option<([f32; 2], HrtfParams)> = None;
        let pose = v.emitter.and_then(|e| self.emitters.get(&e));
        let spatial = loaded.map(|l| l.event.spatial).unwrap_or(SpatialMode::TwoD);
        match (spatial, pose, loaded) {
            (SpatialMode::ThreeD { spread_deg }, Some(pose), Some(loaded)) => {
                let event = &loaded.event;
                let rel = pose.position.relative_to(self.listener.position);
                let distance = rel.length();
                gain *= event.attenuation.gain(distance);
                if let Some(cone) = event.cone {
                    let forward = pose.forward.normalize_or_zero();
                    if distance > 1e-4 && forward != Vec3::ZERO {
                        let to_listener = rel * (-1.0 / distance);
                        let angle = forward
                            .dot(to_listener)
                            .clamp(-1.0, 1.0)
                            .acos()
                            .to_degrees();
                        gain *= cone.gain(angle);
                    }
                }
                let local = self.listener.to_local(rel);
                let spread = spread_deg.max(apparent_spread_deg(pose.size_m, distance)) / 360.0;
                let row = pan(self.config.output, local, spread);
                let share = if media.channels() == 2 { 0.5 } else { 1.0 };
                for side in &mut gains {
                    for (g, r) in side.iter_mut().zip(row.iter()) {
                        *g = r * share;
                    }
                }
                doppler_target =
                    doppler_pitch(rel, self.listener.velocity, pose.velocity, event.doppler);
                cutoff = event.attenuation.air_cutoff_hz(distance);
                if let Some((occ, _)) = v.emitter.and_then(|e| self.occlusion.get(&e)) {
                    gain *= occ.transmission.clamp(0.0, 1.0);
                    if occ.lowpass_hz < 20_000.0 {
                        cutoff = Some(cutoff.map_or(occ.lowpass_hz, |c| c.min(occ.lowpass_hz)));
                    }
                }
                if self.settings.hrtf
                    && self.config.output == OutputProfile::Headphones
                    && self.channels >= 2
                {
                    ears = Some(hrtf_for(local, rate));
                }
            }
            _ => {
                // A pan balances the front pair: the far side fades, the near side stays whole,
                // so a centred voice is unchanged.
                let (l, r) = if v.pan == 0.0 || self.channels < 2 {
                    (1.0, 1.0)
                } else {
                    ((1.0 - v.pan).min(1.0), (1.0 + v.pan).min(1.0))
                };
                let right = 1.min(self.channels - 1);
                if media.channels() == 2 {
                    gains[0][0] = l;
                    gains[1][right] = r;
                } else {
                    gains[0][0] = l;
                    gains[0][right] = r;
                }
            }
        }
        if let Some(loaded) = loaded {
            gain *= db_to_gain(loaded.event.volume_db);
            let mut db = 0.0;
            for (param, binding) in &loaded.bindings {
                let default = loaded
                    .params
                    .iter()
                    .find(|(p, _)| p == param)
                    .map(|(_, d)| d.default)
                    .unwrap_or(0.0);
                let value = self.param_for(instance, *param, default);
                let out = binding.eval(value);
                match binding.target {
                    ParamTarget::VolumeDb => db += out,
                    ParamTarget::PitchSemitones => pitch_st += out,
                    ParamTarget::LowpassHz => cutoff = Some(cutoff.map_or(out, |c| c.min(out))),
                }
            }
            gain *= db_to_gain(db);
        }
        let speed = self.speed_on(v.bus);
        // A held voice is silent rather than stuck on one sample.
        if !gain.is_finite() || speed == 0.0 {
            gain = 0.0;
        }
        for row in &mut gains {
            for g in row.iter_mut() {
                *g *= gain;
            }
        }
        // Doppler moves toward its target over about 100 ms.
        let smooth = (elapsed as f32 / (0.1 * rate)).clamp(0.0, 1.0);
        let doppler = if v.sent.is_none() && !v.resumed {
            doppler_target
        } else {
            v.doppler + (doppler_target - v.doppler) * smooth
        };
        let pitch = blended * semitones(pitch_st) * doppler * speed;
        let step = f64::from(pitch) * f64::from(media.sample_rate()) / f64::from(rate);
        let lowpass = cutoff.map_or(1.0, |hz| one_pole(hz, rate));
        let bus_gain = chain.get(v.bus.0 as usize).copied().unwrap_or(1.0);
        let weight = v.priority.weight();
        let audibility = if weight.is_infinite() {
            f32::INFINITY
        } else {
            gain * bus_gain * weight
        };
        let hrtf = ears.map(|(g, params)| {
            let mut m: GainMatrix = [[0.0; MAX_CHANNELS]; 2];
            m[0][0] = g[0] * gain;
            m[0][1] = g[1] * gain;
            (m, params)
        });
        Some(VoiceMix {
            gains,
            step: if step.is_finite() { step.max(0.0) } else { 1.0 },
            lowpass,
            audibility,
            blended_out: false,
            doppler,
            hrtf,
        })
    }

    fn update_voices(&mut self, now: u64, elapsed: u64, chain: &[f32]) {
        let rate = self.config.sample_rate;
        let mut mixes: Vec<Option<VoiceMix>> = Vec::with_capacity(self.voices.len());
        for v in &self.voices {
            mixes.push(if v.finished {
                None
            } else {
                self.mix_for(v, chain, elapsed)
            });
        }
        let decoding: Vec<bool> = self.voices.iter().map(|v| self.decoding(v.media)).collect();
        for ((v, mix), decoding) in self.voices.iter_mut().zip(&mixes).zip(decoding) {
            let Some(mix) = mix else {
                if decoding && !v.finished {
                    // Its media is still decoding: the voice waits at its start (AUD-20), or
                    // joins in time, if it is music.
                    if v.music.is_none() {
                        v.clock = now;
                    }
                    continue;
                }
                v.finished = true;
                continue;
            };
            v.audibility = mix.audibility;
            v.doppler = mix.doppler;
            if v.rt.is_none() && !v.finished {
                // A voice that was never heard starts from its beginning, however long ago it was
                // asked for (AUD-33); music stays in time.
                if v.waits != Waits::No && v.music.is_none() {
                    v.clock = v.clock.max(now);
                }
                // Virtual voices keep time so they resume in the right place.
                if now > v.clock {
                    v.position += (now - v.clock) as f64 * mix.step;
                    v.clock = now;
                }
                if let Some(media) = match self.media.get(v.media.0 as usize) {
                    Some(MediaSlot::Live { media, .. }) => Some(media),
                    _ => None,
                } {
                    let len = media.frames() as f64;
                    if v.position >= len {
                        if v.looping && len > 0.0 {
                            v.position = media.wrap(v.position);
                        } else {
                            v.finished = true;
                        }
                    }
                }
            }
        }
        // Instance audibility for "quietest" stealing.
        for instance in &mut self.instances {
            instance.audibility = 0.0;
        }
        for v in self.voices.iter().filter(|v| !v.finished) {
            if let Ok(i) = self.instances.binary_search_by_key(&v.instance, |i| i.id) {
                let most = &mut self.instances[i].audibility;
                *most = most.max(v.audibility);
            }
        }
        // Rank: most audible first, then oldest.
        let mut order = std::mem::take(&mut self.order);
        order.clear();
        order.extend(
            (0..self.voices.len())
                .filter(|&i| !self.voices[i].finished && !self.voices[i].stopping),
        );
        order.sort_by(|&a, &b| {
            let (va, vb) = (&self.voices[a], &self.voices[b]);
            vb.audibility
                .partial_cmp(&va.audibility)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(va.key.cmp(&vb.key))
        });
        let budget = self.rt_slots.len();
        let selected: Vec<bool> = {
            let mut s = vec![false; self.voices.len()];
            for &i in order.iter().take(budget) {
                if self.voices[i].audibility > 0.0 {
                    s[i] = true;
                }
            }
            s
        };
        // The HRTF budget: threat cues first, then the most audible. In a competitive mix every
        // threat cue takes the HRTF path whatever the budget, so no setting turns its direction
        // off (AUD-06).
        let budget_hrtf = usize::from(self.settings.hrtf_voices);
        let mut use_hrtf = vec![false; self.voices.len()];
        let mut on_hrtf = 0;
        for threat in [true, false] {
            for &i in &order {
                if on_hrtf >= budget_hrtf && !(threat && self.settings.competitive) {
                    break;
                }
                let eligible = selected[i]
                    && !use_hrtf[i]
                    && mixes[i].is_some_and(|m| m.hrtf.is_some())
                    && (self.voices[i].priority == VoicePriority::Threat) == threat;
                if eligible {
                    use_hrtf[i] = true;
                    on_hrtf += 1;
                }
            }
        }
        self.stats.hrtf_voices = on_hrtf as u32;
        // A voice's gains and HRTF parameters as sent: the ear gains on the HRTF path.
        let send = |mix: &VoiceMix, hrtf: bool| -> (GainMatrix, Option<HrtfParams>) {
            match (hrtf, mix.hrtf) {
                (true, Some((gains, params))) => (gains, Some(params)),
                _ => (mix.gains, None),
            }
        };
        let fade = STEAL_FADE_MS * rate / 1000;
        // Demote first so their slots free up soon.
        let mut commands = Vec::new();
        for (i, v) in self.voices.iter_mut().enumerate() {
            let Some((slot, generation)) = v.rt else {
                continue;
            };
            if v.finished && !v.stopping && !v.demoting {
                v.stopping = true;
                commands.push(RtCommand::Stop {
                    voice: slot,
                    generation,
                    fade_frames: 0,
                });
            } else if !selected[i] && !v.demoting && !v.stopping {
                v.demoting = true;
                let left = mixes[i].is_some_and(|mix| mix.blended_out);
                self.stats.voices_stolen += u64::from(!left);
                commands.push(RtCommand::Stop {
                    voice: slot,
                    generation,
                    fade_frames: fade,
                });
            } else if selected[i]
                && !v.demoting
                && !v.stopping
                && let Some(mix) = mixes[i]
            {
                let (gains, hrtf) = send(&mix, use_hrtf[i]);
                let changed = match v.sent {
                    Some((sent, step, lowpass)) => {
                        !close(&sent, &gains)
                            || (step - mix.step).abs() > 1e-6
                            || (lowpass - mix.lowpass).abs() > 1e-4
                            || !hrtf_close(v.hrtf_sent, hrtf)
                    }
                    None => true,
                };
                if changed {
                    v.sent = Some((gains, mix.step, mix.lowpass));
                    v.hrtf_sent = hrtf;
                    commands.push(RtCommand::Update {
                        voice: slot,
                        generation,
                        gains,
                        step: mix.step,
                        lowpass: mix.lowpass,
                        hrtf,
                    });
                }
            }
        }
        // Promote in rank order while slots are free.
        let mut streams = self.voices.iter().filter(|v| v.stream.is_some()).count();
        let mut stream_bytes = self.stream_bytes();
        for &i in &order {
            if !selected[i] || self.voices[i].rt.is_some() {
                continue;
            }
            let Some(slot) = self.rt_slots.iter().position(|s| *s == RtSlot::Free) else {
                break;
            };
            let Some(mix) = mixes[i] else {
                continue;
            };
            // A streamed voice opens its decoder where the voice is and fills its ring first.
            let mut origin = 0.0;
            let mut stream = None;
            let buffer_ms = self.config.stream_buffer_ms;
            let streamed = self.media_ref(self.voices[i].media).and_then(|m| {
                m.streamed().map(|source| {
                    let ring = StreamFeed::bytes_for(m.channels(), m.sample_rate(), buffer_ms);
                    (source.clone(), m.loop_start() as u64, ring)
                })
            });
            if let Some((source, loop_start, ring)) = streamed {
                if streams >= usize::from(self.config.max_streams) {
                    continue;
                }
                // A ring is charged to the audio budget while it is open; one that does not fit
                // leaves the voice virtual until memory is freed (AUD-15).
                if self.media_bytes + stream_bytes + ring > self.config.memory_budget_bytes {
                    continue;
                }
                let v = &self.voices[i];
                let start = v.position.max(0.0).floor();
                match StreamFeed::open(
                    &source,
                    start as u64,
                    v.looping,
                    loop_start,
                    self.config.stream_buffer_ms,
                    self.opus_gate.as_ref(),
                    v.music.is_none() || v.start_frame <= now + self.first_fill_lead(),
                ) {
                    Ok(opened) => {
                        if let Some(refiller) = &self.refiller {
                            refiller.add(&opened.0);
                        }
                        origin = start;
                        stream_bytes += opened.0.bytes();
                        stream = Some(opened);
                        streams += 1;
                    }
                    Err(_) => {
                        self.voices[i].finished = true;
                        continue;
                    }
                }
            }
            let (gains, hrtf) = send(&mix, use_hrtf[i]);
            let v = &mut self.voices[i];
            self.rt_generation[slot] = self.rt_generation[slot].wrapping_add(1);
            let generation = self.rt_generation[slot];
            self.rt_slots[slot] = RtSlot::Busy(v.key);
            v.rt = Some((slot as u32, generation));
            v.sent = Some((gains, mix.step, mix.lowpass));
            v.hrtf_sent = hrtf;
            let marker = v.posted_at.is_some() && !v.resumed;
            let reader = stream.map(|(feed, reader)| {
                v.stream = Some(feed);
                reader
            });
            let late = v.music.is_some() && v.clock > v.start_frame;
            commands.push(RtCommand::Start(
                VoiceStart {
                    voice: slot as u32,
                    generation,
                    media: v.media.0,
                    bus: v.bus.0,
                    // A virtual music voice's position is where it is at its clock.
                    start_frame: if late { v.clock } else { v.start_frame },
                    cursor: v.position - origin,
                    origin,
                    step: mix.step,
                    looping: v.looping,
                    gains,
                    lowpass: mix.lowpass,
                    fade_in_frames: if v.resumed || late { fade } else { 0 },
                    hrtf,
                    marker,
                    level: v.music.map(|(_, level)| level),
                },
                reader,
            ));
        }
        for (i, v) in self.voices.iter_mut().enumerate() {
            if mixes[i].is_none() {
                // Its media is still decoding: no update could have started it yet.
                continue;
            }
            v.waits = match v.waits {
                _ if v.rt.is_some() || !selected[i] => Waits::No,
                Waits::First => Waits::Slot(now + u64::from(SLOT_WAIT_MS * rate / 1000)),
                Waits::Slot(until) if now < until => v.waits,
                _ => Waits::No,
            };
        }
        self.order = order;
        for command in commands {
            self.send(command);
        }
    }

    /// Bytes held by every open stream's ring.
    fn stream_bytes(&self) -> u64 {
        self.voices
            .iter()
            .filter_map(|v| v.stream.as_ref())
            .map(|feed| feed.bytes())
            .sum()
    }

    fn collect_finished(&mut self) {
        // Finished voices still holding a slot wait for the audio thread to report them.
        let mut transient = Vec::new();
        self.voices.retain(|v| {
            let gone = v.finished && v.rt.is_none();
            if gone {
                transient.push(v.media);
            }
            !gone
        });
        let mut live: Vec<u64> = self.voices.iter().map(|v| v.instance).collect();
        live.sort_unstable();
        self.instances.retain(|i| live.binary_search(&i.id).is_ok());
        for media in transient {
            let is_transient = matches!(
                self.media.get(media.0 as usize),
                Some(MediaSlot::Live {
                    transient: true,
                    ..
                })
            );
            if is_transient && !self.voices.iter().any(|v| v.media == media) {
                self.unload_media(media);
            }
        }
    }

    // ---------------------------------------------------------------- rendering and stats

    /// Renders interleaved output on the calling thread (headless engines, and outputs that
    /// wait for a gesture), after an [`AudioEngine::update`].
    pub fn mix_into(&mut self, out: &mut [f32]) -> Result<(), AudioError> {
        self.update();
        match &mut self.backend {
            Backend::Headless(renderer)
            | Backend::Held(renderer, _)
            | Backend::Lost(Lost {
                renderer: Some(renderer),
                ..
            }) => {
                renderer.process(out);
                Ok(())
            }
            _ => Err(AudioError::NotHeadless),
        }
    }

    /// Renders the next `frames` frames of interleaved output (headless engines and outputs
    /// that wait for a gesture; others return silence).
    pub fn mix(&mut self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * self.channels];
        let _ = self.mix_into(&mut out);
        out
    }

    pub fn stats(&self) -> AudioStats {
        let mut stats = self.stats.clone();
        stats.real_voices = self.voices.iter().filter(|v| v.rt.is_some()).count() as u32;
        stats.virtual_voices = self
            .voices
            .iter()
            .filter(|v| v.rt.is_none() && !v.finished)
            .count() as u32;
        stats.instances = self.instances.len() as u32;
        stats.max_real_voices = self.rt_slots.len() as u32;
        stats.max_virtual_voices = self.config.max_virtual_voices;
        stats.frames_rendered = self.now();
        stats.callbacks = self.shared.callbacks.load(Ordering::Relaxed);
        stats.underruns = self.shared.device_errors.load(Ordering::Relaxed);
        let last_ns = self.shared.last_callback_ns.load(Ordering::Relaxed) as f32;
        stats.last_callback_us = last_ns / 1000.0;
        stats.max_callback_us = self.shared.max_callback_ns.load(Ordering::Relaxed) as f32 / 1000.0;
        let buffer_s = self.config.buffer_frames.max(1) as f32 / self.config.sample_rate as f32;
        stats.rt_load = last_ns / 1e9 / buffer_s;
        stats.media_bytes = self.media_bytes;
        stats.stream_bytes = self.stream_bytes();
        stats.streams = self.voices.iter().filter(|v| v.stream.is_some()).count() as u32;
        stats.stream_underruns = self.shared.stream_underruns.load(Ordering::Relaxed);
        stats.pending_decodes = self.pending_decodes() as u32;
        stats.stream_min_lead_ms = match self.shared.stream_lead_us.load(Ordering::Relaxed) {
            0 => None,
            us => Some((us - 1) as f32 / 1000.0),
        };
        stats
    }
}

impl SoundSink for AudioEngine {
    fn post(
        &mut self,
        event: SoundEventId,
        emitter: Entity,
        params: &[(ParamId, f32)],
    ) -> EventInstance {
        Self::post(self, event, Some(emitter), params)
    }

    fn post_faded(
        &mut self,
        event: SoundEventId,
        emitter: Entity,
        params: &[(ParamId, f32)],
        fade_in_ms: u16,
    ) -> EventInstance {
        Self::post_faded(self, event, Some(emitter), params, fade_in_ms)
    }

    fn set_param(&mut self, on: EventInstance, param: ParamId, value: f32, interp_ms: u16) {
        Self::set_param(self, on, param, value, interp_ms);
    }

    fn set_switch(&mut self, emitter: Entity, group: SwitchId, value: SwitchId) {
        Self::set_switch(self, Some(emitter), group, value);
    }

    fn stop(&mut self, instance: EventInstance, fade_ms: u16) {
        Self::stop(self, instance, fade_ms);
    }

    fn is_playing(&self, instance: EventInstance) -> bool {
        Self::is_playing(self, instance)
    }
}

struct Pick {
    media: MediaId,
    volume_db: f32,
    pitch_semitones: f32,
    looping: bool,
    blends: Vec<BlendStage>,
}

fn set_ramp(ramp: &mut Ramp, value: f32, interp_ms: u16, rate: f32) {
    ramp.target = value;
    if interp_ms == 0 {
        ramp.value = value;
        ramp.per_frame = 0.0;
    } else {
        let frames = f32::from(interp_ms) * rate / 1000.0;
        ramp.per_frame = (value - ramp.value).abs() / frames.max(1.0);
    }
}

fn semitones(st: f32) -> f32 {
    let r = 2f32.powf(st / 12.0);
    if r.is_finite() {
        r
    } else {
        1.0
    }
}

/// One-pole low-pass coefficient for `cutoff_hz`; 1 is open.
fn one_pole(cutoff_hz: f32, sample_rate: f32) -> f32 {
    if !cutoff_hz.is_finite() || cutoff_hz >= 0.45 * sample_rate {
        return 1.0;
    }
    let a = 1.0 - (-2.0 * std::f32::consts::PI * cutoff_hz.max(10.0) / sample_rate).exp();
    a.clamp(0.0, 1.0)
}

fn hrtf_close(a: Option<HrtfParams>, b: Option<HrtfParams>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a
            .delay
            .iter()
            .chain(&a.shadow)
            .zip(b.delay.iter().chain(&b.shadow))
            .all(|(x, y)| (x - y).abs() < 1e-3),
        _ => false,
    }
}

fn close(a: &GainMatrix, b: &GainMatrix) -> bool {
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .all(|(x, y)| (x - y).abs() < 1e-4)
}

/// A clock for [`AudioEngine::set_occlusion_timer`]: seconds, from any start.
pub type OcclusionTimer = Box<dyn FnMut() -> f64 + Send>;

/// The most rays one occlusion round casts (the module spec's acoustics row, AUD-16): twelve
/// emitters of five rays.
pub const OCCLUSION_RAY_BUDGET: usize = 64;
/// One direct and four jittered rays per emitter ([`occlusion_rays`]).
pub(crate) const RAYS_PER_EMITTER: usize = 5;
/// The acoustics job's target and hard limit, in seconds (`bench_occlusion`).
pub const OCCLUSION_TARGET_S: f64 = 0.20e-3;
pub const OCCLUSION_HARD_LIMIT_S: f64 = 0.40e-3;

/// The occlusion rounds' ray budget (AUD-16): a round that takes longer than the hard limit
/// halves the next round's rays (never below one emitter's), and one within the target doubles
/// them back toward [`OCCLUSION_RAY_BUDGET`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RayBudget {
    rays: usize,
}

impl Default for RayBudget {
    fn default() -> Self {
        Self {
            rays: OCCLUSION_RAY_BUDGET,
        }
    }
}

impl RayBudget {
    pub(crate) fn rays(&self) -> usize {
        self.rays
    }

    /// The emitters a round casts for: whole emitters inside the budget, at least one.
    pub(crate) fn emitters(&self) -> usize {
        (self.rays / RAYS_PER_EMITTER).max(1)
    }

    /// Adjusts the budget by the time the round's job took.
    pub(crate) fn after_job(&mut self, seconds: f64) {
        if seconds > OCCLUSION_HARD_LIMIT_S {
            self.rays = (self.rays / 2).max(RAYS_PER_EMITTER);
        } else if seconds <= OCCLUSION_TARGET_S {
            self.rays = (self.rays * 2).min(OCCLUSION_RAY_BUDGET);
        }
    }
}
