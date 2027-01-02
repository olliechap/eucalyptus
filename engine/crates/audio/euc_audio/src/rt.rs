//! The real-time half: [`AudioRenderer`] mixes pre-decided voices into the device buffer.
//!
//! Everything here runs on the audio thread. It never allocates, locks or blocks: voices, buses
//! and media slots are allocated when the renderer is built, commands arrive through the
//! lock-free ring, and media is handed back to the game thread to be freed there.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use web_time::Instant;

use crate::codec::{decode_adpcm_block, media_data, media_format, MediaCodec, ADPCM_BLOCK_FRAMES};
use crate::cue::{HrtfParams, HRTF_DELAY_FRAMES};
use crate::music::Level;
use crate::ring::{Consumer, Producer};
use crate::source::GameSource;
use crate::spatial::{ChannelGains, MAX_CHANNELS};

/// Frames rendered per inner block.
pub const BLOCK: usize = 128;
/// Most buses the mixer has.
pub const MAX_BUSES: usize = 32;
/// Frames a gain change takes to arrive, so parameter moves do not click.
const RAMP_FRAMES: u32 = 240;

/// Per source channel (mono or stereo) per output channel gains.
pub(crate) type GainMatrix = [ChannelGains; 2];

/// Media shared read-only with the audio thread: decoded PCM, resident ADPCM the mixer
/// decodes as it plays, or streamed media, which the mixer reads from a voice's ring.
#[derive(Debug)]
pub struct Media {
    data: MediaData,
    channels: usize,
    sample_rate: u32,
    frames: usize,
    /// The frame a looping voice goes back to at the end.
    loop_start: usize,
}

impl Media {
    /// Interleaved samples with 1 or 2 channels; other channel counts are refused. Looping
    /// voices go back to frame `loop_start` (0 when it is outside the media), so an intro
    /// plays once.
    pub(crate) fn with_loop(
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
        loop_start: usize,
    ) -> Option<Self> {
        if !(1..=2).contains(&channels) || sample_rate == 0 {
            return None;
        }
        let frames = samples.len() / channels;
        let samples: Box<[f32]> = samples[..frames * channels]
            .iter()
            .map(|s| if s.is_finite() { *s } else { 0.0 })
            .collect();
        Some(Self {
            data: MediaData::Pcm(samples),
            channels,
            sample_rate,
            frames,
            loop_start: if loop_start < frames { loop_start } else { 0 },
        })
    }

    /// Encoded media (see `codec`). Resident 16-bit PCM is decoded here; resident ADPCM stays
    /// encoded and the mixer decodes it; streamed media is read through a stream per voice.
    pub(crate) fn encoded(
        bytes: Arc<[u8]>,
        streamed: bool,
        loop_start: usize,
    ) -> Result<Self, crate::AudioError> {
        let format = media_format(&bytes)?;
        // Streamed media is decoded only when a voice starts, so a build without the decoder
        // refuses Opus here rather than playing it as silence.
        if format.codec == MediaCodec::Opus && !euc_audio_codec::opus_decodes() {
            return Err(crate::AudioError::Decode(
                euc_audio_codec::no_opus_reason().into(),
            ));
        }
        let frames = usize::try_from(format.frames)
            .map_err(|_| crate::AudioError::Decode("media too long".into()))?;
        let data = match (streamed, format.codec) {
            (true, _) => MediaData::Streamed(StreamSource::Encoded(bytes)),
            (false, MediaCodec::ImaAdpcm) => MediaData::Adpcm(bytes),
            (false, _) => {
                let (samples, _) = crate::codec::decode_media(&bytes)?;
                MediaData::Pcm(samples.into_boxed_slice())
            }
        };
        Ok(Self {
            data,
            channels: format.channels,
            sample_rate: format.sample_rate,
            frames,
            loop_start: if loop_start < frames { loop_start } else { 0 },
        })
    }

    /// Media whose voices read a source the game makes (AUD-27).
    pub(crate) fn made(source: GameSource) -> Self {
        Self {
            channels: source.format.channels,
            sample_rate: source.format.sample_rate,
            frames: usize::try_from(source.frames()).unwrap_or(usize::MAX),
            loop_start: 0,
            data: MediaData::Streamed(StreamSource::Made(Arc::new(source))),
        }
    }

    /// What streamed media is read from.
    pub(crate) fn streamed(&self) -> Option<&StreamSource> {
        match &self.data {
            MediaData::Streamed(source) => Some(source),
            _ => None,
        }
    }

    pub(crate) fn loop_start(&self) -> usize {
        self.loop_start
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    /// Wraps a play position past the end back into the loop.
    pub(crate) fn wrap(&self, cursor: f64) -> f64 {
        let len = self.frames as f64;
        if cursor < len || self.frames == 0 {
            return cursor;
        }
        let start = self.loop_start as f64;
        start + (cursor - len) % (len - start)
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Resident bytes: decoded samples, or the encoded data.
    pub fn bytes(&self) -> u64 {
        match &self.data {
            MediaData::Pcm(samples) => (samples.len() * std::mem::size_of::<f32>()) as u64,
            MediaData::Adpcm(bytes) | MediaData::Streamed(StreamSource::Encoded(bytes)) => {
                bytes.len() as u64
            }
            MediaData::Streamed(StreamSource::Made(source)) => source.bytes,
        }
    }
}

#[derive(Debug)]
enum MediaData {
    Pcm(Box<[f32]>),
    /// Encoded media, header and all.
    Adpcm(Arc<[u8]>),
    Streamed(StreamSource),
}

/// What a streamed voice's decoder reads.
#[derive(Clone, Debug)]
pub(crate) enum StreamSource {
    /// Encoded media, header and all.
    Encoded(Arc<[u8]>),
    /// A source the game makes.
    Made(Arc<GameSource>),
}

/// The audio thread's end of a stream: decoded frames, and whether the decoder has finished.
/// It goes back to the game thread with its voice, so it is never dropped on the audio thread.
pub(crate) struct StreamReader {
    pub frames: Consumer<f32>,
    pub ended: Arc<AtomicBool>,
}

/// Start of a real voice.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VoiceStart {
    pub voice: u32,
    pub generation: u32,
    pub media: u32,
    pub bus: u32,
    /// Absolute frame to start on. Earlier frames start at once.
    pub start_frame: u64,
    pub cursor: f64,
    pub step: f64,
    pub looping: bool,
    pub gains: GainMatrix,
    /// One-pole low-pass coefficient; 1 is open.
    pub lowpass: f32,
    pub fade_in_frames: u32,
    /// Per-ear delay and shadow when the voice is in the HRTF budget.
    pub hrtf: Option<HrtfParams>,
    /// Report the first sample's time for the latency marker.
    pub marker: bool,
    /// For a streamed voice, the media frame its stream starts at; `cursor` counts from it.
    pub origin: f64,
    /// A music voice's level over time (AUD-08). Such a voice is also locked to the clock:
    /// `cursor` is where it is at `start_frame`, so one that starts late or whose stream ran
    /// dry skips ahead rather than playing out of time with the layers beside it.
    pub level: Option<Level>,
}

/// Game thread to audio thread.
pub(crate) enum RtCommand {
    AttachMedia {
        slot: u32,
        media: Arc<Media>,
    },
    DetachMedia {
        slot: u32,
    },
    /// A streamed voice comes with its stream.
    Start(VoiceStart, Option<StreamReader>),
    Update {
        voice: u32,
        generation: u32,
        gains: GainMatrix,
        step: f64,
        lowpass: f32,
        hrtf: Option<HrtfParams>,
    },
    /// A music voice's new level over time.
    Level {
        voice: u32,
        generation: u32,
        level: Level,
    },
    Stop {
        voice: u32,
        generation: u32,
        fade_frames: u32,
    },
    Bus {
        bus: u32,
        parent: u32,
        gain: f32,
        lowpass: f32,
    },
    Master {
        mono: bool,
        night: bool,
        muted: bool,
    },
    /// A bus's echo: its settings (`None` turns it off) and, when the bus needs one, a new
    /// zeroed delay line `delay_frames * channels` long. The old line goes back to be freed.
    Echo {
        bus: u32,
        params: Option<RtEchoParams>,
        line: Option<Box<[f32]>>,
    },
}

/// A bus echo's settings as the audio thread uses them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RtEchoParams {
    pub delay_frames: usize,
    pub feedback: f32,
    /// One-pole low-pass coefficient in the loop; 1 is open.
    pub lowpass: f32,
    pub wet: f32,
}

/// Audio thread to game thread.
pub(crate) enum RtEvent {
    /// A voice stopped. `natural` is true when it ran to its end.
    VoiceEnded {
        voice: u32,
        generation: u32,
        cursor: f64,
        natural: bool,
        stream: Option<StreamReader>,
    },
    /// A stream whose start the audio thread refused.
    StreamReturned(StreamReader),
    /// Media the game asked to detach, returned so it is freed off the audio thread.
    MediaDetached { slot: u32, media: Arc<Media> },
    /// A bus echo's delay line that a new one replaced, freed on the game thread.
    EchoLineReturned(Box<[f32]>),
    /// A marked voice's first sample: the callback that rendered it started at callback_at,
    /// the sample is offset frames into that callback's rames.
    VoiceStarted {
        voice: u32,
        generation: u32,
        callback_at: Instant,
        offset: u32,
        frames: u32,
    },
}

/// Counters both threads read.
#[derive(Debug, Default)]
pub(crate) struct RtShared {
    pub frames: AtomicU64,
    pub callbacks: AtomicU64,
    pub last_callback_ns: AtomicU64,
    pub max_callback_ns: AtomicU64,
    pub device_errors: AtomicU64,
    pub active_voices: AtomicU64,
    /// Blocks in which a streamed voice found its ring empty and played silence.
    pub stream_underruns: AtomicU64,
    /// One more than the least lead any stream had after a block, in microseconds of media;
    /// 0 until a stream plays.
    pub stream_lead_us: AtomicU64,
}

impl RtShared {
    fn record_lead(&self, us: u64) {
        let _ = self
            .stream_lead_us
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |old| {
                (old == 0 || us + 1 < old).then_some(us + 1)
            });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VoiceState {
    Free,
    Playing,
    /// Ended, waiting for room in the event ring to say so.
    Unreported {
        natural: bool,
    },
}

struct RtVoice {
    state: VoiceState,
    generation: u32,
    media: u32,
    bus: u32,
    start_frame: u64,
    cursor: f64,
    step: f64,
    target_step: f64,
    looping: bool,
    gains: GainMatrix,
    gain_step: GainMatrix,
    target: GainMatrix,
    ramp_left: u32,
    lowpass: f32,
    target_lowpass: f32,
    lp: [f32; 2],
    fade: f32,
    fade_step: f32,
    stopping: bool,
    hrtf: Option<HrtfParams>,
    /// The delay each ear is at now; it glides to the target so a move does not click.
    ear_delay: [f32; 2],
    ear_lp: [f32; 2],
    delay_line: [f32; HRTF_DELAY_FRAMES],
    delay_pos: usize,
    marker: bool,
    /// Frames into this callback of the first sample of a marked voice.
    marker_offset: Option<u32>,
    stream: Option<StreamReader>,
    origin: f64,
    /// A music voice's level; see [`VoiceStart::level`].
    level: Option<Level>,
    /// The last two frames taken from the stream, and how many it has given.
    window: [[f32; 2]; 2],
    popped: u64,
    /// The ADPCM block decoded into `adpcm`, if any.
    adpcm_block: Option<usize>,
    adpcm: [f32; ADPCM_BLOCK_FRAMES * 2],
}

/// What a voice reads for one output frame.
enum Fetch {
    Pair([f32; 2], [f32; 2]),
    /// The stream's ring ran dry.
    Starved,
    Ended,
}

impl RtVoice {
    /// Frames `i` and `next` of resident media.
    fn fetch_resident(&mut self, media: &Media, i: usize, next: Option<usize>) -> Fetch {
        let channels = media.channels;
        let mut a = [0.0; 2];
        let mut b = [0.0; 2];
        match &media.data {
            MediaData::Pcm(samples) => {
                for s in 0..channels {
                    a[s] = samples[i * channels + s];
                    b[s] = next.map_or(0.0, |n| samples[n * channels + s]);
                }
            }
            MediaData::Adpcm(bytes) => {
                a = self.adpcm_frame(bytes, media, i);
                if let Some(n) = next {
                    b = self.adpcm_frame(bytes, media, n);
                }
            }
            MediaData::Streamed(_) => return Fetch::Ended,
        }
        Fetch::Pair(a, b)
    }

    fn adpcm_frame(&mut self, bytes: &[u8], media: &Media, frame: usize) -> [f32; 2] {
        let block = frame / ADPCM_BLOCK_FRAMES;
        if self.adpcm_block != Some(block) {
            // `adpcm` holds a whole stereo block, so the decode never refuses it.
            let _ = decode_adpcm_block(
                media_data(bytes),
                media.channels,
                media.frames as u64,
                block,
                &mut self.adpcm,
            );
            self.adpcm_block = Some(block);
        }
        let at = (frame % ADPCM_BLOCK_FRAMES) * media.channels;
        let mut out = [0.0; 2];
        out[..media.channels].copy_from_slice(&self.adpcm[at..at + media.channels]);
        out
    }

    /// Frames `i` and `i + 1` of the voice's stream, taking frames from its ring as needed.
    fn fetch_stream(&mut self, channels: usize, i: usize) -> Fetch {
        let Some(stream) = self.stream.as_mut() else {
            return Fetch::Ended;
        };
        let need = i as u64 + 2;
        while self.popped < need {
            // Read `ended` first: once it is set, everything the decoder wrote is in the ring.
            let ended = stream.ended.load(Ordering::Acquire);
            if stream.frames.len() < channels {
                if !ended {
                    return Fetch::Starved;
                }
                // The last frame plays against silence, as resident media's does.
                if self.popped == i as u64 + 1 {
                    return Fetch::Pair(self.window[1], [0.0; 2]);
                }
                return Fetch::Ended;
            }
            let mut frame = [0.0; 2];
            stream.frames.pop_slice(&mut frame[..channels]);
            self.window = [self.window[1], frame];
            self.popped += 1;
        }
        Fetch::Pair(self.window[0], self.window[1])
    }
}

impl RtVoice {
    const FREE: RtVoice = RtVoice {
        state: VoiceState::Free,
        generation: 0,
        media: 0,
        bus: 0,
        start_frame: 0,
        cursor: 0.0,
        step: 1.0,
        target_step: 1.0,
        looping: false,
        gains: [[0.0; MAX_CHANNELS]; 2],
        gain_step: [[0.0; MAX_CHANNELS]; 2],
        target: [[0.0; MAX_CHANNELS]; 2],
        ramp_left: 0,
        lowpass: 1.0,
        target_lowpass: 1.0,
        lp: [0.0; 2],
        fade: 1.0,
        fade_step: 0.0,
        stopping: false,
        hrtf: None,
        ear_delay: [0.0; 2],
        ear_lp: [0.0; 2],
        delay_line: [0.0; HRTF_DELAY_FRAMES],
        delay_pos: 0,
        marker: false,
        marker_offset: None,
        stream: None,
        origin: 0.0,
        level: None,
        window: [[0.0; 2]; 2],
        popped: 0,
        adpcm_block: None,
        adpcm: [0.0; ADPCM_BLOCK_FRAMES * 2],
    };
}

struct MediaSlot {
    media: Option<Arc<Media>>,
    /// Detached, waiting for room in the event ring to go back.
    returning: Option<Arc<Media>>,
}

#[derive(Clone, Copy)]
struct RtBus {
    configured: bool,
    parent: u32,
    gain: f32,
    target_gain: f32,
    lowpass: f32,
    lp: [f32; MAX_CHANNELS],
}

impl RtBus {
    const DEFAULT: RtBus = RtBus {
        configured: false,
        parent: 0,
        gain: 1.0,
        target_gain: 1.0,
        lowpass: 1.0,
        lp: [0.0; MAX_CHANNELS],
    };
}

/// A bus's echo on the audio thread: a delay line the game thread allocated, read and written
/// at `pos`, and the loop's low-pass state per channel.
struct RtEcho {
    params: Option<RtEchoParams>,
    line: Option<Box<[f32]>>,
    /// A replaced line waiting for room in the event ring to go back.
    returning: Option<Box<[f32]>>,
    pos: usize,
    lp: [f32; MAX_CHANNELS],
}

/// Below this an echo's state is flushed to zero (about -400 dB).
const DENORMAL_FLOOR: f32 = 1e-20;

impl RtEcho {
    const OFF: RtEcho = RtEcho {
        params: None,
        line: None,
        returning: None,
        pos: 0,
        lp: [0.0; MAX_CHANNELS],
    };

    /// Runs one bus's block through the echo; does nothing when it is off.
    fn process(&mut self, own: &mut [f32], channels: usize) {
        let (Some(p), Some(line)) = (self.params, self.line.as_deref_mut()) else {
            return;
        };
        // The game sizes the line for the delay; a shorter one (never sent) plays at its length.
        let delay = p.delay_frames.min(line.len() / channels);
        if delay == 0 {
            return;
        }
        if self.pos >= delay {
            self.pos = 0;
        }
        for frame in own.chunks_exact_mut(channels) {
            let tap = &mut line[self.pos * channels..(self.pos + 1) * channels];
            for ((x, d), lp) in frame.iter_mut().zip(tap.iter_mut()).zip(&mut self.lp) {
                *lp += p.lowpass * (*d - *lp);
                // A tail decayed past hearing is flushed to zero: denormals cost the audio
                // thread far more than normal numbers.
                if lp.abs() < DENORMAL_FLOOR {
                    *lp = 0.0;
                }
                *d = *x + p.feedback * *lp;
                *x += p.wet * *lp;
            }
            self.pos += 1;
            if self.pos == delay {
                self.pos = 0;
            }
        }
    }
}

struct Master {
    mono: bool,
    night: bool,
    muted: bool,
    mute_gain: f32,
    comp_env: f32,
    limit_gain: f32,
}

/// The real-time mixer. The device callback calls [`AudioRenderer::process`]; headless and
/// offline renders call it on the calling thread with the same result.
pub struct AudioRenderer {
    sample_rate: u32,
    channels: usize,
    voices: Box<[RtVoice]>,
    media: Box<[MediaSlot]>,
    pending_returns: usize,
    pending_reports: usize,
    buses: [RtBus; MAX_BUSES],
    echoes: [RtEcho; MAX_BUSES],
    /// Replaced echo lines waiting to go back.
    pending_lines: usize,
    bus_count: usize,
    bus_buf: Box<[f32]>,
    commands: Consumer<RtCommand>,
    events: Producer<RtEvent>,
    shared: Arc<RtShared>,
    master: Master,
    frame: u64,
    /// When the current callback started, its length and where the current block starts in it.
    callback_at: Instant,
    callback_frames: u32,
    block_offset: u32,
}

impl AudioRenderer {
    pub(crate) fn new(
        sample_rate: u32,
        channels: usize,
        max_voices: usize,
        media_slots: usize,
        commands: Consumer<RtCommand>,
        events: Producer<RtEvent>,
        shared: Arc<RtShared>,
    ) -> Self {
        let channels = channels.clamp(1, MAX_CHANNELS);
        Self {
            sample_rate: sample_rate.max(1),
            channels,
            voices: (0..max_voices).map(|_| RtVoice::FREE).collect(),
            media: (0..media_slots)
                .map(|_| MediaSlot {
                    media: None,
                    returning: None,
                })
                .collect(),
            pending_returns: 0,
            pending_reports: 0,
            buses: [RtBus::DEFAULT; MAX_BUSES],
            echoes: [const { RtEcho::OFF }; MAX_BUSES],
            pending_lines: 0,
            bus_count: 1,
            bus_buf: vec![0.0; MAX_BUSES * BLOCK * channels].into_boxed_slice(),
            commands,
            events,
            shared,
            master: Master {
                mono: false,
                night: false,
                muted: false,
                mute_gain: 1.0,
                comp_env: 0.0,
                limit_gain: 1.0,
            },
            frame: 0,
            callback_at: Instant::now(),
            callback_frames: 0,
            block_offset: 0,
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Fills `out` (interleaved, [`AudioRenderer::channels`] wide) with the next frames.
    /// Real-time safe: no allocation, no locks, no blocking.
    pub fn process(&mut self, out: &mut [f32]) {
        let started = Instant::now();
        self.callback_at = started;
        self.drain_commands();
        self.retry_returns();
        let channels = self.channels;
        let frames = out.len() / channels;
        self.callback_frames = frames as u32;
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(BLOCK);
            self.block_offset = done as u32;
            self.render_block(&mut out[done * channels..(done + n) * channels], n);
            self.frame += n as u64;
            done += n;
        }
        for sample in &mut out[frames * channels..] {
            *sample = 0.0;
        }
        let active = self
            .voices
            .iter()
            .filter(|v| v.state == VoiceState::Playing)
            .count();
        let shared = &self.shared;
        shared.frames.fetch_add(frames as u64, Ordering::Release);
        shared.callbacks.fetch_add(1, Ordering::Relaxed);
        shared.active_voices.store(active as u64, Ordering::Relaxed);
        let ns = started.elapsed().as_nanos() as u64;
        shared.last_callback_ns.store(ns, Ordering::Relaxed);
        shared.max_callback_ns.fetch_max(ns, Ordering::Relaxed);
    }

    fn drain_commands(&mut self) {
        while let Some(command) = self.commands.pop() {
            match command {
                RtCommand::AttachMedia { slot, media } => {
                    let Some(entry) = self.media.get_mut(slot as usize) else {
                        // Out of range: hand it straight back rather than free it here.
                        let _ = self.events.push(RtEvent::MediaDetached { slot, media });
                        continue;
                    };
                    // The game never attaches to a busy slot. If it did, the old media goes
                    // back like a detach. The game keeps its own reference until the media
                    // comes back, so no drop here can free memory.
                    if let Some(old) = entry.media.replace(media) {
                        if entry.returning.is_none() {
                            entry.returning = Some(old);
                            self.pending_returns += 1;
                        } else {
                            let _ = self
                                .events
                                .push(RtEvent::MediaDetached { slot, media: old });
                        }
                    }
                }
                RtCommand::DetachMedia { slot } => {
                    for i in 0..self.voices.len() {
                        if self.voices[i].state == VoiceState::Playing
                            && self.voices[i].media == slot
                        {
                            self.end_voice(i, false);
                        }
                    }
                    if let Some(entry) = self.media.get_mut(slot as usize)
                        && let Some(media) = entry.media.take()
                    {
                        match self.events.push(RtEvent::MediaDetached { slot, media }) {
                            Ok(()) => {}
                            Err(RtEvent::MediaDetached { media, .. }) => {
                                if entry.returning.is_none() {
                                    entry.returning = Some(media);
                                    self.pending_returns += 1;
                                } else {
                                    entry.media = Some(media);
                                }
                            }
                            Err(_) => {}
                        }
                    }
                }
                RtCommand::Start(start, stream) => self.start(&start, stream),
                RtCommand::Update {
                    voice,
                    generation,
                    gains,
                    step,
                    lowpass,
                    hrtf,
                } => {
                    if let Some(v) = self.voices.get_mut(voice as usize)
                        && v.state == VoiceState::Playing
                        && v.generation == generation
                    {
                        if let (Some(h), None) = (hrtf, v.hrtf) {
                            v.ear_delay = h.delay;
                        }
                        v.hrtf = hrtf;
                        v.target = gains;
                        for ((step, to), from) in v.gain_step.iter_mut().zip(&gains).zip(&v.gains) {
                            for ((st, t), f) in step.iter_mut().zip(to).zip(from) {
                                *st = (t - f) / RAMP_FRAMES as f32;
                            }
                        }
                        v.ramp_left = RAMP_FRAMES;
                        v.target_step = step;
                        v.target_lowpass = lowpass;
                    }
                }
                RtCommand::Level {
                    voice,
                    generation,
                    level,
                } => {
                    if let Some(v) = self.voices.get_mut(voice as usize)
                        && v.state == VoiceState::Playing
                        && v.generation == generation
                    {
                        v.level = Some(level);
                    }
                }
                RtCommand::Stop {
                    voice,
                    generation,
                    fade_frames,
                } => {
                    let index = voice as usize;
                    let matches = self.voices.get(index).is_some_and(|v| {
                        v.state == VoiceState::Playing && v.generation == generation
                    });
                    if matches {
                        if fade_frames == 0 || self.frame < self.voices[index].start_frame {
                            self.end_voice(index, false);
                        } else {
                            let v = &mut self.voices[index];
                            v.stopping = true;
                            v.fade_step = -v.fade.max(1e-3) / fade_frames as f32;
                        }
                    }
                }
                RtCommand::Bus {
                    bus,
                    parent,
                    gain,
                    lowpass,
                } => {
                    let index = bus as usize;
                    if index < MAX_BUSES {
                        let b = &mut self.buses[index];
                        b.parent = if index == 0 { 0 } else { parent.min(bus - 1) };
                        b.target_gain = gain;
                        b.lowpass = lowpass;
                        if !b.configured {
                            b.gain = gain;
                            b.configured = true;
                        }
                        self.bus_count = self.bus_count.max(index + 1);
                    }
                }
                RtCommand::Master { mono, night, muted } => {
                    self.master.mono = mono;
                    self.master.night = night;
                    self.master.muted = muted;
                }
                RtCommand::Echo { bus, params, line } => {
                    let Some(echo) = self.echoes.get_mut(bus as usize) else {
                        if let Some(line) = line {
                            self.return_line(line);
                        }
                        continue;
                    };
                    echo.params = params;
                    if let Some(line) = line {
                        echo.pos = 0;
                        echo.lp = [0.0; MAX_CHANNELS];
                        if let Some(old) = echo.line.replace(line) {
                            self.return_line(old);
                        }
                    }
                }
            }
        }
    }

    fn start(&mut self, start: &VoiceStart, stream: Option<StreamReader>) {
        let index = start.voice as usize;
        if index < self.voices.len() && self.voices[index].state == VoiceState::Playing {
            self.end_voice(index, false);
        }
        if self
            .voices
            .get(index)
            .is_none_or(|v| v.state != VoiceState::Free)
        {
            // The old voice has not been reported yet. Refuse rather than lose it, and send the
            // stream back so it is not freed here.
            if let Some(stream) = stream
                && let Err(RtEvent::StreamReturned(stream)) =
                    self.events.push(RtEvent::StreamReturned(stream))
            {
                // No room to send it back: leaking it is better than freeing on this thread.
                std::mem::forget(stream);
            }
            return;
        }
        let v = &mut self.voices[index];
        *v = RtVoice::FREE;
        v.stream = stream;
        v.origin = start.origin;
        v.state = VoiceState::Playing;
        v.generation = start.generation;
        v.media = start.media;
        v.bus = start.bus.min(MAX_BUSES as u32 - 1);
        v.start_frame = start.start_frame;
        v.cursor = start.cursor.max(0.0);
        v.step = start.step;
        v.target_step = start.step;
        v.level = start.level;
        if v.level.is_some() {
            v.cursor += self.frame.saturating_sub(start.start_frame) as f64 * start.step;
        }
        v.looping = start.looping;
        v.gains = start.gains;
        v.target = start.gains;
        v.lowpass = start.lowpass;
        v.target_lowpass = start.lowpass;
        v.hrtf = start.hrtf;
        if let Some(h) = start.hrtf {
            v.ear_delay = h.delay;
        }
        v.marker = start.marker;
        if start.fade_in_frames > 0 {
            v.fade = 0.0;
            v.fade_step = 1.0 / start.fade_in_frames as f32;
        }
    }

    fn end_voice(&mut self, index: usize, natural: bool) {
        let v = &mut self.voices[index];
        match self.events.push(RtEvent::VoiceEnded {
            voice: index as u32,
            generation: v.generation,
            cursor: v.origin + v.cursor,
            natural,
            stream: v.stream.take(),
        }) {
            Ok(()) => v.state = VoiceState::Free,
            Err(event) => {
                if let RtEvent::VoiceEnded { stream, .. } = event {
                    v.stream = stream;
                }
                v.state = VoiceState::Unreported { natural };
                self.pending_reports += 1;
            }
        }
    }

    /// Sends a replaced echo line back to the game thread, or keeps it until there is room.
    fn return_line(&mut self, line: Box<[f32]>) {
        if let Err(RtEvent::EchoLineReturned(line)) =
            self.events.push(RtEvent::EchoLineReturned(line))
        {
            match self.echoes.iter_mut().find(|e| e.returning.is_none()) {
                Some(echo) => {
                    echo.returning = Some(line);
                    self.pending_lines += 1;
                }
                // Every bus already holds a line waiting: leaking one is better than freeing
                // it on this thread.
                None => std::mem::forget(line),
            }
        }
    }

    fn retry_returns(&mut self) {
        if self.pending_lines > 0 {
            for echo in self.echoes.iter_mut() {
                if let Some(line) = echo.returning.take() {
                    match self.events.push(RtEvent::EchoLineReturned(line)) {
                        Ok(()) => self.pending_lines -= 1,
                        Err(RtEvent::EchoLineReturned(line)) => {
                            echo.returning = Some(line);
                            break;
                        }
                        Err(_) => break,
                    }
                }
            }
        }
        if self.pending_reports > 0 {
            for (index, v) in self.voices.iter_mut().enumerate() {
                if let VoiceState::Unreported { natural } = v.state {
                    let event = RtEvent::VoiceEnded {
                        voice: index as u32,
                        generation: v.generation,
                        cursor: v.origin + v.cursor,
                        natural,
                        stream: v.stream.take(),
                    };
                    if let Err(event) = self.events.push(event) {
                        if let RtEvent::VoiceEnded { stream, .. } = event {
                            v.stream = stream;
                        }
                        break;
                    }
                    v.state = VoiceState::Free;
                    self.pending_reports -= 1;
                }
            }
        }
        if self.pending_returns > 0 {
            for (slot, entry) in self.media.iter_mut().enumerate() {
                if let Some(media) = entry.returning.take() {
                    match self.events.push(RtEvent::MediaDetached {
                        slot: slot as u32,
                        media,
                    }) {
                        Ok(()) => self.pending_returns -= 1,
                        Err(RtEvent::MediaDetached { media, .. }) => {
                            entry.returning = Some(media);
                            break;
                        }
                        Err(_) => break,
                    }
                }
            }
        }
    }

    fn render_block(&mut self, out: &mut [f32], frames: usize) {
        let channels = self.channels;
        let span = frames * channels;
        let bus_count = self.bus_count;
        for bus in 0..bus_count {
            self.bus_buf[bus * BLOCK * channels..bus * BLOCK * channels + span].fill(0.0);
        }
        for index in 0..self.voices.len() {
            if self.voices[index].state != VoiceState::Playing {
                continue;
            }
            let ended = self.render_voice(index, frames);
            if let Some(offset) = self.voices[index].marker_offset.take() {
                // A full ring drops the marker; the voice plays on.
                let _ = self.events.push(RtEvent::VoiceStarted {
                    voice: index as u32,
                    generation: self.voices[index].generation,
                    callback_at: self.callback_at,
                    offset,
                    frames: self.callback_frames,
                });
            }
            if let Some(natural) = ended {
                self.end_voice(index, natural);
            }
        }
        // Children were created after their parents, so they have higher ids: fold upward.
        for bus in (0..bus_count).rev() {
            let b = &mut self.buses[bus];
            let start_gain = b.gain;
            let end_gain = b.target_gain;
            b.gain = end_gain;
            let a = b.lowpass;
            let parent = b.parent as usize;
            let (lower, upper) = self.bus_buf.split_at_mut(bus * BLOCK * channels);
            let own = &mut upper[..span];
            if a < 1.0 {
                for frame in own.chunks_exact_mut(channels) {
                    for (x, lp) in frame.iter_mut().zip(&mut b.lp) {
                        *lp += a * (*x - *lp);
                        *x = *lp;
                    }
                }
            }
            // The echo sits after the bus's low-pass and before its volume (AUD-24).
            self.echoes[bus].process(own, channels);
            for (f, frame) in own.chunks_exact_mut(channels).enumerate() {
                let g = start_gain + (end_gain - start_gain) * (f + 1) as f32 / frames as f32;
                for x in frame {
                    *x *= g;
                }
            }
            if bus > 0 {
                let dst = &mut lower[parent * BLOCK * channels..parent * BLOCK * channels + span];
                for (d, s) in dst.iter_mut().zip(own.iter()) {
                    *d += *s;
                }
            }
        }
        out[..span].copy_from_slice(&self.bus_buf[..span]);
        self.master_stage(out, frames);
    }

    /// Mixes one voice into its bus. Returns `Some(natural)` when it ended.
    fn render_voice(&mut self, index: usize, frames: usize) -> Option<bool> {
        let channels = self.channels;
        let frame0 = self.frame;
        let block_offset = self.block_offset;
        let v = &mut self.voices[index];
        let Some(media) = self
            .media
            .get(v.media as usize)
            .and_then(|slot| slot.media.as_deref())
        else {
            return Some(false);
        };
        if media.frames == 0 {
            return Some(true);
        }
        let bus = v.bus as usize;
        let buf = &mut self.bus_buf[bus * BLOCK * channels..(bus + 1) * BLOCK * channels];
        let src_channels = media.channels;
        let len = media.frames as f64;
        let streamed = v.stream.is_some();
        if v.level.is_some() && !streamed && v.cursor >= len {
            // A music voice that started so late that it would already have ended.
            return Some(true);
        }
        // Step and low-pass move to their targets across the block.
        let step_delta = (v.target_step - v.step) / frames as f64;
        let lp_delta = (v.target_lowpass - v.lowpass) / frames as f32;
        for f in 0..frames {
            if frame0 + (f as u64) < v.start_frame {
                continue;
            }
            let i = v.cursor as usize;
            let frac = (v.cursor - i as f64) as f32;
            let fetched = if streamed {
                v.fetch_stream(src_channels, i)
            } else {
                let next = if i + 1 < media.frames {
                    Some(i + 1)
                } else if v.looping {
                    Some(media.loop_start)
                } else {
                    None
                };
                v.fetch_resident(media, i, next)
            };
            let (a, b) = match fetched {
                Fetch::Pair(a, b) => (a, b),
                Fetch::Ended => return Some(true),
                Fetch::Starved => {
                    // An underrun: silence until the decoder catches up, never a decode here.
                    // A stream whose first frames have not arrived is still starting, not
                    // under-run: a browser's WebCodecs answers a frame after the stream opens
                    // (AUD-20); natively the ring is filled before the voice starts.
                    if v.popped > 0 {
                        self.shared.stream_underruns.fetch_add(1, Ordering::Relaxed);
                    }
                    if v.level.is_some() {
                        // Music keeps time through the gap; the late frames are dropped.
                        v.cursor += v.step * (frames - f) as f64;
                    }
                    // A voice that is stopping ends on time, though nothing comes to fade.
                    if v.stopping {
                        v.fade += v.fade_step * (frames - f) as f32;
                        if v.fade <= 0.0 {
                            return Some(false);
                        }
                    }
                    break;
                }
            };
            let mut x = [0.0f32; 2];
            for (s, xs) in x.iter_mut().enumerate().take(src_channels) {
                *xs = a[s] + (b[s] - a[s]) * frac;
            }
            v.lowpass += lp_delta;
            if v.lowpass < 1.0 {
                for (s, xs) in x.iter_mut().enumerate().take(src_channels) {
                    v.lp[s] += v.lowpass * (*xs - v.lp[s]);
                    *xs = v.lp[s];
                }
            }
            if v.ramp_left > 0 {
                v.ramp_left -= 1;
                if v.ramp_left == 0 {
                    v.gains = v.target;
                } else {
                    for s in 0..src_channels {
                        for c in 0..channels {
                            v.gains[s][c] += v.gain_step[s][c];
                        }
                    }
                }
            }
            if v.fade_step != 0.0 {
                v.fade = (v.fade + v.fade_step).clamp(0.0, 1.0);
                if v.fade >= 1.0 && v.fade_step > 0.0 {
                    v.fade_step = 0.0;
                }
            }
            let fade = match &v.level {
                Some(level) => v.fade * level.value(frame0 + f as u64),
                None => v.fade,
            };
            if v.marker {
                v.marker = false;
                v.marker_offset = Some(block_offset + f as u32);
            }
            let out = &mut buf[f * channels..(f + 1) * channels];
            match v.hrtf {
                Some(h) if channels >= 2 => {
                    // One delay line per voice: each ear reads it at its own delay, then its
                    // head shadow, then its gain.
                    let mono = x.iter().take(src_channels).sum::<f32>() / src_channels as f32;
                    v.delay_line[v.delay_pos] = mono;
                    for (ear, o) in out.iter_mut().enumerate().take(2) {
                        let d = &mut v.ear_delay[ear];
                        *d += (h.delay[ear] - *d).clamp(-0.05, 0.05);
                        let back = d.clamp(0.0, (HRTF_DELAY_FRAMES - 2) as f32);
                        let whole = back as usize;
                        let frac = back - whole as f32;
                        let len = HRTF_DELAY_FRAMES;
                        let a = v.delay_line[(v.delay_pos + len - whole) % len];
                        let b = v.delay_line[(v.delay_pos + len - whole - 1) % len];
                        let sample = a + (b - a) * frac;
                        v.ear_lp[ear] += h.shadow[ear] * (sample - v.ear_lp[ear]);
                        *o += v.ear_lp[ear] * v.gains[0][ear] * fade;
                    }
                    v.delay_pos = (v.delay_pos + 1) % HRTF_DELAY_FRAMES;
                }
                _ => {
                    for (c, o) in out.iter_mut().enumerate() {
                        let mut sum = 0.0;
                        for (s, xs) in x.iter().enumerate().take(src_channels) {
                            sum += xs * v.gains[s][c];
                        }
                        *o += sum * fade;
                    }
                }
            }
            if v.stopping && v.fade <= 0.0 {
                return Some(false);
            }
            v.step += step_delta;
            v.cursor += v.step.max(0.0);
            // A stream loops in its decoder, so its cursor only counts up.
            if !streamed && v.cursor >= len {
                if v.looping {
                    v.cursor = media.wrap(v.cursor);
                } else {
                    return Some(true);
                }
            }
        }
        v.step = v.target_step;
        v.lowpass = v.target_lowpass;
        // A music stream opens before its start and may fill later; its lead counts from there.
        if let Some(stream) = &v.stream
            && frame0 + frames as u64 > v.start_frame
            && !stream.ended.load(Ordering::Acquire)
        {
            let lead = (stream.frames.len() / src_channels) as u64;
            self.shared
                .record_lead(lead * 1_000_000 / u64::from(media.sample_rate));
        }
        None
    }

    /// Mono fold-down, night compression, mute and the peak limiter.
    fn master_stage(&mut self, out: &mut [f32], frames: usize) {
        let channels = self.channels;
        let m = &mut self.master;
        let release = (-1.0 / (0.25 * self.sample_rate as f32)).exp();
        let mute_step = 1.0 / (0.05 * self.sample_rate as f32);
        for f in 0..frames {
            let frame = &mut out[f * channels..(f + 1) * channels];
            if m.mono && channels > 1 {
                let mean = frame.iter().sum::<f32>() / channels as f32;
                frame.fill(mean);
            }
            let peak = frame.iter().fold(0.0f32, |p, s| p.max(s.abs()));
            let mut gain = 1.0;
            if m.night {
                // 3:1 above -24 dBFS, then 12 dB of make-up.
                m.comp_env = peak.max(m.comp_env * release);
                let threshold = 0.063;
                if m.comp_env > threshold {
                    gain *= (threshold / m.comp_env).powf(2.0 / 3.0);
                }
                gain *= 3.98;
            }
            let target_mute = if m.muted { 0.0 } else { 1.0 };
            if m.mute_gain < target_mute {
                m.mute_gain = (m.mute_gain + mute_step).min(1.0);
            } else if m.mute_gain > target_mute {
                m.mute_gain = (m.mute_gain - mute_step).max(0.0);
            }
            gain *= m.mute_gain;
            // Limiter: instant attack to the ceiling, slow release.
            let ceiling = 0.98;
            let level = peak * gain * m.limit_gain;
            if level > ceiling {
                m.limit_gain *= ceiling / level;
            } else {
                m.limit_gain = (m.limit_gain / release).min(1.0);
            }
            let g = gain * m.limit_gain;
            for s in frame.iter_mut() {
                *s *= g;
            }
        }
    }
}
