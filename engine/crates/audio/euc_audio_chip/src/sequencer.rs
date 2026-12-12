//! Chip-tune songs and the sequencer that plays them on a [`ChipSynth`].
//!
//! A [`ChipSong`] is one program of [`ChipEvent`]s with an entry point per channel
//! ([`ChipTrack`]), plus the wave tables and drum kit it plays. The sequencer steps once per
//! frame (70,224 chip clocks, about 59.7 Hz, as a handheld's vertical blank): each track
//! counts down its note, then reads events until the next note or rest. Note lengths come from
//! the track's speed and the song's tempo with a carried fraction, so tempos that do not
//! divide a frame keep time over a whole song.
//!
//! [`render_song`] plays a song into PCM: a one-shot sound to its end, or a looping song as an
//! intro and a loop body ([`RenderedSong::loop_start`]), found by running the sequencer ahead
//! until every looping track has gone round its endless loop twice.

use serde::{Deserialize, Serialize};

use crate::chip::{ChipChannel, ChipSynth, CHIP_CLOCK_HZ};
use crate::soft::SoftVoice;

/// The song format this build writes; it reads every version from 1 up to it. Version 2 added
/// soft voices ([`ChipEvent::Voice`], AUD-25).
pub const CHIP_SONG_VERSION: u32 = 2;
/// The first version with [`ChipEvent::Voice`].
const SOFT_VOICE_VERSION: u32 = 2;
/// Chip clocks in one sequencer frame.
pub const FRAME_CLOCKS: u32 = 70_224;
/// The tempo at which one speed unit lasts one frame.
pub const TEMPO_ONE_FRAME: u16 = 256;
/// Events a track may read in one frame before it is stopped as stuck.
const MAX_EVENTS_PER_FRAME: u32 = 4096;
/// Nested calls a track may make.
const MAX_CALL_DEPTH: usize = 4;
/// Longest song [`render_song`] renders, in frames (ten minutes).
const MAX_FRAMES: u64 = 60 * 60 * 10;
/// How long a one-shot sound may ring after its tracks end, in frames.
const MAX_TAIL_FRAMES: u64 = 120;

/// A pitch register value for each of the twelve notes, C to B, at the lowest octave. A note
/// at octave `n` shifts it right `n - 1` places and adds 2048.
///
/// Provenance (AUD-14): equal-tempered pitch registers for C2 to B2, each within one of
/// 2048 − 131072 / f, with f the note's frequency in Hz (A4 = 440 Hz), stored with the top five
/// bits set. `note_table_is_equal_tempered` checks every entry against that formula.
pub const NOTE_TABLE: [u16; 12] = [
    0xF82C, 0xF89D, 0xF907, 0xF96B, 0xF9CA, 0xFA23, 0xFA77, 0xFAC7, 0xFB12, 0xFB58, 0xFB9B, 0xFBDA,
];

/// One step of a track's program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ChipEvent {
    /// A note: `pitch` 0 (C) to 11 (B) at the current octave, for `length` speed units.
    Note { pitch: u8, length: u8 },
    /// Silence for `length` speed units.
    Rest { length: u8 },
    /// On the noise channel: starts drum `drum` (an index into [`ChipSong::drums`]) and waits
    /// `length` speed units.
    DrumNote { drum: u8, length: u8 },
    /// The octave of later notes, 1-8.
    Octave(u8),
    /// Speed (frames per unit at tempo 256), and the envelope for later notes: start volume
    /// 0-15 and fade (positive falls, negative rises, each step `|fade|` 64ths of a second; 0
    /// holds). On the wave channel `volume` is the output level (0 mute, 1 full, 2 half, 3 a
    /// quarter) and `fade` the wave table. The noise channel takes only the speed.
    NoteType { speed: u8, volume: u8, fade: i8 },
    /// Speed alone, for the noise channel's drums.
    Speed(u8),
    /// The song's tempo: speed units last `tempo / 256` frames. Tracks with their own tempo
    /// ignore it.
    Tempo(u16),
    /// Pulse duty: 0 is 12.5%, 1 25%, 2 50%, 3 75%.
    Duty(u8),
    /// Duties to rotate through, one a frame.
    DutyPattern([u8; 4]),
    /// Vibrato on later notes: after `delay` frames, the pitch register's low byte swings up
    /// by `depth` rounded up over two and down by `depth` over two, changing every `rate + 1`
    /// frames.
    Vibrato { delay: u8, depth: u8, rate: u8 },
    /// The next note slides to `pitch` at `octave`, arriving `length - 1` frames before it ends.
    PitchSlide { length: u16, octave: u8, pitch: u8 },
    /// Raises every later note's pitch register by one, or stops doing so.
    TogglePerfectPitch,
    /// Which channels play left and right, as masks: bit 0 is pulse 1, bit 3 noise. Each
    /// channel takes it at its next note.
    Panning { left: u8, right: u8 },
    /// Master volume per side, 0-7.
    Volume { left: u8, right: u8 },
    /// The first pulse channel's sweep: every `period` 128ths of a second (0 off) the pitch
    /// register moves by itself shifted right by `|shift|`, up for positive, down for negative.
    Sweep { period: u8, shift: i8 },
    /// A raw pulse or wave note: `length` units at the track's speed and tempo, an envelope,
    /// and a pitch register value.
    SquareNote {
        length: u8,
        volume: u8,
        fade: i8,
        frequency: u16,
    },
    /// A raw noise note: `length` units, an envelope, and the noise polynomial (clock shift in
    /// bits 4-7, bit 3 for the short sequence, divisor code in bits 0-2).
    NoiseNote {
        length: u8,
        volume: u8,
        fade: i8,
        poly: u8,
    },
    /// Jumps to event `target`: `count` times in all for the section it closes, or forever
    /// when 0. A track has one loop counter, so loops do not nest.
    Loop { count: u8, target: u32 },
    /// Runs the events at `target` until a [`ChipEvent::Ret`].
    Call(u32),
    /// Returns from a call, or ends the track.
    Ret,
    /// The track's channel plays later notes on a soft voice (AUD-25), or on its chip sound
    /// again with `None`. With a soft voice every channel takes notes, vibrato, pitch slides
    /// and `NoteType`'s volume and fade as a pulse channel does (on the wave and noise channels
    /// too), and its raw notes set the voice's pitch register. Song version 2 and later.
    Voice(Option<SoftVoice>),
}

/// Where one channel starts in a song's program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChipTrack {
    pub channel: ChipChannel,
    /// Index of the track's first event.
    pub start: u32,
    /// A tempo of the track's own, which [`ChipEvent::Tempo`] does not change (sound effects
    /// play at a fixed tempo whatever the music does).
    #[serde(default)]
    pub tempo: Option<u16>,
}

/// A song or sound effect for the chip: a program, its tracks, its wave tables and drums.
/// Saved as RON (see [`ChipSong::from_ron`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChipSong {
    pub version: u32,
    pub name: String,
    /// The starting tempo ([`TEMPO_ONE_FRAME`] is a frame per speed unit).
    #[serde(default = "default_tempo")]
    pub tempo: u16,
    /// Added to every note's pitch register (wrapping at 11 bits) and noise polynomial
    /// (wrapping at 8), to play the same program higher or lower.
    #[serde(default)]
    pub freq_offset: u16,
    pub events: Vec<ChipEvent>,
    pub tracks: Vec<ChipTrack>,
    /// Wave tables, 32 samples of 0-15 each, picked by the wave channel's `NoteType`.
    #[serde(default)]
    pub waves: Vec<[u8; 32]>,
    /// Drum programs for [`ChipEvent::DrumNote`]: noise notes and a `Ret`, played at one
    /// frame per unit on the noise channel.
    #[serde(default)]
    pub drums: Vec<Vec<ChipEvent>>,
}

fn default_tempo() -> u16 {
    TEMPO_ONE_FRAME
}

/// What is wrong with a song.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChipSongError {
    #[error("chip song is version {0}; this build reads 1 to {CHIP_SONG_VERSION}")]
    Version(u32),
    #[error("chip song: {0}")]
    Parse(String),
    #[error("chip song {song}: {what}")]
    Invalid { song: String, what: String },
}

impl ChipSong {
    /// An empty song of this version.
    pub fn new(name: &str) -> Self {
        Self {
            version: CHIP_SONG_VERSION,
            name: name.to_string(),
            tempo: TEMPO_ONE_FRAME,
            freq_offset: 0,
            events: Vec::new(),
            tracks: Vec::new(),
            waves: Vec::new(),
            drums: Vec::new(),
        }
    }

    /// Reads and checks a song saved as RON.
    pub fn from_ron(text: &str) -> Result<Self, ChipSongError> {
        let song: Self = ron::from_str(text).map_err(|e| ChipSongError::Parse(e.to_string()))?;
        song.validate()?;
        Ok(song)
    }

    /// The song as RON.
    pub fn to_ron(&self) -> Result<String, ChipSongError> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(|e| ChipSongError::Parse(e.to_string()))
    }

    /// Checks the version (any from 1 to [`CHIP_SONG_VERSION`], so older songs load as they
    /// are), that every jump and track start is inside the program, and that soft voices are
    /// finite and only in songs of a version that has them.
    pub fn validate(&self) -> Result<(), ChipSongError> {
        if !(1..=CHIP_SONG_VERSION).contains(&self.version) {
            return Err(ChipSongError::Version(self.version));
        }
        let invalid = |what: String| ChipSongError::Invalid {
            song: self.name.clone(),
            what,
        };
        for (i, e) in self.events.iter().enumerate() {
            if let ChipEvent::Voice(voice) = e {
                if self.version < SOFT_VOICE_VERSION {
                    return Err(invalid(format!(
                        "event {i} is a soft voice, which needs song version {SOFT_VOICE_VERSION}"
                    )));
                }
                if voice.is_some_and(|v| !v.is_finite()) {
                    return Err(invalid(format!("event {i}'s soft voice is not finite")));
                }
            }
        }
        let len = self.events.len() as u32;
        for t in &self.tracks {
            if t.start >= len {
                return Err(invalid(format!(
                    "track {:?} starts past the end",
                    t.channel
                )));
            }
        }
        let check = |events: &[ChipEvent], len: u32, kind: &str| -> Result<(), ChipSongError> {
            for (i, e) in events.iter().enumerate() {
                match e {
                    ChipEvent::Loop { target, .. } | ChipEvent::Call(target) if *target >= len => {
                        return Err(invalid(format!("{kind} event {i} jumps past the end")))
                    }
                    _ => {}
                }
            }
            Ok(())
        };
        check(&self.events, len, "song")?;
        for drum in &self.drums {
            check(drum, drum.len() as u32, "drum")?;
        }
        Ok(())
    }
}

/// The pitch register for `pitch` (0-11) at `octave` (1-8).
pub fn note_frequency(pitch: u8, octave: u8) -> u16 {
    let base = NOTE_TABLE[usize::from(pitch % 12)] as i16;
    let shift = u32::from(octave.clamp(1, 8) - 1);
    ((base >> shift) as u16).wrapping_add(0x800)
}

/// Envelope register byte for a volume and a fade.
fn envelope_byte(volume: u8, fade: i8) -> u8 {
    let low = if fade < 0 {
        8 | (fade.unsigned_abs() & 7)
    } else {
        fade as u8 & 7
    };
    (volume & 15) << 4 | low
}

#[derive(Clone, Copy, Debug, Default)]
struct Slide {
    target: u16,
    current: u16,
    step: u8,
    step_frac: u8,
    frac: u8,
    down: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Drum {
    drum: usize,
    pc: usize,
    delay: u16,
    frac: u8,
}

#[derive(Clone, Debug)]
struct Track {
    channel: ChipChannel,
    tempo: Option<u16>,
    pc: usize,
    active: bool,
    calls: [usize; MAX_CALL_DEPTH],
    depth: usize,
    loop_count: u8,
    delay: u16,
    frac: u8,
    speed: u8,
    envelope: u8,
    wave: u8,
    wave_level: u8,
    octave: u8,
    duty: u8,
    pattern: Option<u8>,
    vib_delay_reload: u8,
    vib_delay: u8,
    vib_up: u8,
    vib_down: u8,
    vib_rate: u8,
    vib_counter: u8,
    vib_rising: bool,
    freq: u16,
    perfect_pitch: bool,
    /// The soft voice the track's channel plays, if any (AUD-25).
    soft: Option<SoftVoice>,
    slide_next: Option<(u8, u16)>,
    slide: Option<Slide>,
    drum: Option<Drum>,
    /// The frames of the first two endless-loop jumps, for finding the loop.
    jumps: [Option<u64>; 2],
    /// Where the endless loop goes back to.
    loop_target: Option<usize>,
    /// When finding the loop: the frame each event first ran.
    seen: Vec<u64>,
    ended: Option<u64>,
}

impl Track {
    fn new(t: &ChipTrack) -> Self {
        Self {
            channel: t.channel,
            tempo: t.tempo,
            pc: t.start as usize,
            active: true,
            calls: [0; MAX_CALL_DEPTH],
            depth: 0,
            loop_count: 1,
            delay: 1,
            frac: 0,
            speed: 1,
            envelope: 0,
            wave: 0,
            wave_level: 0,
            octave: 8,
            duty: 0,
            pattern: None,
            vib_delay_reload: 0,
            vib_delay: 0,
            vib_up: 0,
            vib_down: 0,
            vib_rate: 0,
            vib_counter: 0,
            vib_rising: false,
            freq: 0,
            perfect_pitch: false,
            soft: None,
            slide_next: None,
            slide: None,
            drum: None,
            jumps: [None, None],
            loop_target: None,
            seen: Vec::new(),
            ended: None,
        }
    }
}

/// Plays a [`ChipSong`] on a [`ChipSynth`], one frame at a time. Deterministic: the same song
/// at the same sample rate renders the same samples, in one call or many.
#[derive(Clone, Debug)]
pub struct ChipPlayer {
    song: ChipSong,
    synth: ChipSynth,
    tracks: Vec<Track>,
    tempo: u16,
    panning: u8,
    frame: u64,
    /// Clock units since the last frame (a clock is `sample_rate` units).
    clock: i64,
    frame_units: i64,
    sample_units: i64,
}

impl ChipPlayer {
    /// A player at the start of `song`, rendering at `sample_rate`.
    pub fn new(song: ChipSong, sample_rate: u32) -> Self {
        let synth = ChipSynth::new(sample_rate);
        let rate = i64::from(synth.sample_rate());
        let tracks = song.tracks.iter().map(Track::new).collect();
        let frame_units = i64::from(FRAME_CLOCKS) * rate;
        Self {
            tempo: song.tempo,
            song,
            synth,
            tracks,
            panning: 0xff,
            frame: 0,
            // The first frame runs before the first sample.
            clock: frame_units,
            frame_units,
            sample_units: i64::from(CHIP_CLOCK_HZ),
        }
    }

    pub fn song(&self) -> &ChipSong {
        &self.song
    }

    pub fn synth(&self) -> &ChipSynth {
        &self.synth
    }

    /// Frames stepped so far.
    pub fn frames(&self) -> u64 {
        self.frame
    }

    /// Whether every track has ended.
    pub fn ended(&self) -> bool {
        self.tracks.iter().all(|t| !t.active && t.drum.is_none())
    }

    /// Whether any channel still sounds.
    pub fn audible(&self) -> bool {
        ChipChannel::ALL.iter().any(|c| self.synth.is_audible(*c))
    }

    /// Renders the next stereo sample, stepping the sequencer when a frame starts.
    pub fn sample(&mut self) -> (f32, f32) {
        if self.clock >= self.frame_units {
            self.clock -= self.frame_units;
            self.step_frame();
        }
        self.clock += self.sample_units;
        self.synth.sample()
    }

    /// Renders interleaved stereo into `out`.
    pub fn render(&mut self, out: &mut [f32]) {
        for frame in out.as_chunks_mut::<2>().0 {
            let (l, r) = self.sample();
            frame[0] = l;
            frame[1] = r;
        }
    }

    /// Whether the next [`ChipPlayer::sample`] starts a frame.
    fn at_frame(&self) -> bool {
        self.clock >= self.frame_units
    }

    /// Steps the sequencer one frame without rendering.
    pub fn step_frame(&mut self) {
        let frame = self.frame;
        for i in 0..self.tracks.len() {
            if !self.tracks[i].active {
                continue;
            }
            if self.tracks[i].delay <= 1 {
                self.next_note(i, frame);
            } else {
                self.tracks[i].delay -= 1;
                self.effects(i);
            }
        }
        for i in 0..self.tracks.len() {
            self.step_drum(i);
        }
        self.frame += 1;
    }

    fn tempo_of(&self, i: usize) -> u16 {
        self.tracks[i].tempo.unwrap_or(self.tempo)
    }

    /// Sets the track's delay for a note `length` units long.
    fn note_delay(&mut self, i: usize, length: u8) {
        let tempo = u32::from(self.tempo_of(i));
        let t = &mut self.tracks[i];
        let units = (u32::from(length) * u32::from(t.speed)) & 0xff;
        let total = (u32::from(t.frac) + units * tempo) & 0xffff;
        t.frac = (total & 0xff) as u8;
        let delay = (total >> 8) as u16;
        t.delay = if delay == 0 { 256 } else { delay };
    }

    fn end_track(&mut self, i: usize, frame: u64) {
        let t = &mut self.tracks[i];
        t.active = false;
        t.ended.get_or_insert(frame);
        // A music voice that ends goes quiet; a raw sound rings out on its envelope.
        if t.tempo.is_none() && t.channel != ChipChannel::Noise {
            self.synth.silence(t.channel);
        }
    }

    fn next_note(&mut self, i: usize, frame: u64) {
        {
            let t = &mut self.tracks[i];
            t.vib_delay = t.vib_delay_reload;
            t.slide = None;
        }
        for _ in 0..MAX_EVENTS_PER_FRAME {
            let pc = self.tracks[i].pc;
            let Some(event) = self.song.events.get(pc).cloned() else {
                self.end_track(i, frame);
                return;
            };
            let t = &mut self.tracks[i];
            t.pc += 1;
            if let Some(seen) = t.seen.get_mut(pc)
                && *seen == u64::MAX
            {
                *seen = frame;
            }
            let channel = t.channel;
            match event {
                ChipEvent::Ret => {
                    let t = &mut self.tracks[i];
                    if t.depth > 0 {
                        t.depth -= 1;
                        t.pc = t.calls[t.depth];
                    } else {
                        self.end_track(i, frame);
                        return;
                    }
                }
                ChipEvent::Call(target) => {
                    let t = &mut self.tracks[i];
                    if t.depth < MAX_CALL_DEPTH {
                        t.calls[t.depth] = t.pc;
                        t.depth += 1;
                        t.pc = target as usize;
                    }
                }
                ChipEvent::Loop { count, target } => {
                    let t = &mut self.tracks[i];
                    if count == 0 {
                        t.pc = target as usize;
                        t.loop_target.get_or_insert(target as usize);
                        if t.jumps[0].is_none() {
                            t.jumps[0] = Some(frame);
                        } else if t.jumps[1].is_none() {
                            t.jumps[1] = Some(frame);
                        }
                    } else if t.loop_count == count {
                        t.loop_count = 1;
                    } else {
                        t.loop_count += 1;
                        t.pc = target as usize;
                    }
                }
                ChipEvent::NoteType {
                    speed,
                    volume,
                    fade,
                } => {
                    let t = &mut self.tracks[i];
                    t.speed = speed;
                    if channel == ChipChannel::Wave {
                        t.wave = fade as u8 & 15;
                        t.wave_level = volume & 3;
                    }
                    // The pulse channels' envelope, and a soft voice's on any channel.
                    t.envelope = envelope_byte(volume, fade);
                }
                ChipEvent::Speed(speed) => self.tracks[i].speed = speed,
                ChipEvent::Octave(o) => self.tracks[i].octave = o.clamp(1, 8),
                ChipEvent::TogglePerfectPitch => {
                    let t = &mut self.tracks[i];
                    t.perfect_pitch = !t.perfect_pitch;
                }
                ChipEvent::Vibrato { delay, depth, rate } => {
                    let t = &mut self.tracks[i];
                    t.vib_delay_reload = delay;
                    t.vib_delay = delay;
                    t.vib_up = depth / 2 + depth % 2;
                    t.vib_down = depth / 2;
                    t.vib_rate = rate & 15;
                    t.vib_counter = rate & 15;
                }
                ChipEvent::PitchSlide {
                    length,
                    octave,
                    pitch,
                } => {
                    let modifier = length.saturating_sub(1).min(255) as u8;
                    self.tracks[i].slide_next = Some((modifier, note_frequency(pitch, octave)));
                }
                ChipEvent::Duty(d) => self.tracks[i].duty = d & 3,
                ChipEvent::DutyPattern(p) => {
                    let byte = (p[0] & 3) << 6 | (p[1] & 3) << 4 | (p[2] & 3) << 2 | (p[3] & 3);
                    let t = &mut self.tracks[i];
                    t.pattern = Some(byte);
                    t.duty = byte >> 6;
                }
                ChipEvent::Tempo(tempo) => {
                    if self.tracks[i].tempo.is_none() {
                        self.tempo = tempo;
                        for t in self.tracks.iter_mut().filter(|t| t.tempo.is_none()) {
                            t.frac = 0;
                        }
                    }
                }
                ChipEvent::Panning { left, right } => {
                    self.panning = (left & 15) << 4 | (right & 15);
                }
                ChipEvent::Volume { left, right } => self.synth.set_master_volume(left, right),
                ChipEvent::Voice(voice) => {
                    self.tracks[i].soft = voice;
                    self.synth.set_soft_voice(channel, voice);
                }
                ChipEvent::Sweep { period, shift } => {
                    let neg = if shift < 0 { 8 } else { 0 };
                    self.synth
                        .set_sweep((period & 7) << 4 | neg | (shift.unsigned_abs() & 7));
                }
                ChipEvent::Note { pitch, length } => {
                    self.note_delay(i, length);
                    if channel != ChipChannel::Noise || self.tracks[i].soft.is_some() {
                        let octave = self.tracks[i].octave;
                        self.play_note(i, note_frequency(pitch, octave));
                    }
                    return;
                }
                ChipEvent::Rest { length } => {
                    self.note_delay(i, length);
                    self.tracks[i].slide_next = None;
                    match channel {
                        ChipChannel::Wave if self.tracks[i].soft.is_none() => {
                            self.synth.set_output(channel, false, false)
                        }
                        ChipChannel::Noise if self.tracks[i].drum.is_some() => {}
                        _ => {
                            self.synth.set_envelope(channel, 0x08);
                            let freq = self.synth.frequency(channel);
                            self.synth.trigger(channel, freq);
                        }
                    }
                    return;
                }
                ChipEvent::DrumNote { drum, length } => {
                    self.note_delay(i, length);
                    if usize::from(drum) < self.song.drums.len() {
                        self.tracks[i].drum = Some(Drum {
                            drum: usize::from(drum),
                            pc: 0,
                            delay: 1,
                            frac: 0,
                        });
                    }
                    return;
                }
                ChipEvent::SquareNote {
                    length,
                    volume,
                    fade,
                    frequency,
                } => {
                    self.note_delay(i, length);
                    let t = &self.tracks[i];
                    let duty = t.pattern.map_or(t.duty, |p| p >> 6);
                    self.synth.set_duty(channel, duty);
                    self.synth
                        .set_envelope(channel, envelope_byte(volume, fade));
                    self.route(channel);
                    let freq = frequency.wrapping_add(self.song.freq_offset) & 0x7ff;
                    self.synth.trigger(channel, freq);
                    return;
                }
                ChipEvent::NoiseNote {
                    length,
                    volume,
                    fade,
                    poly,
                } => {
                    self.note_delay(i, length);
                    self.noise_note(volume, fade, poly);
                    return;
                }
            }
        }
        // A program that never reaches a note would hang the frame: stop the track.
        self.end_track(i, frame);
    }

    fn noise_note(&mut self, volume: u8, fade: i8, poly: u8) {
        self.synth
            .set_envelope(ChipChannel::Noise, envelope_byte(volume, fade));
        self.synth
            .set_noise(poly.wrapping_add(self.song.freq_offset as u8));
        self.route(ChipChannel::Noise);
        // The chip's noise ignores the pitch; a soft voice keeps the one it has.
        let freq = self.synth.frequency(ChipChannel::Noise);
        self.synth.trigger(ChipChannel::Noise, freq);
    }

    fn route(&mut self, channel: ChipChannel) {
        let bit = channel.index();
        let left = self.panning >> (4 + bit) & 1 != 0;
        let right = self.panning >> bit & 1 != 0;
        self.synth.set_output(channel, left, right);
    }

    fn play_note(&mut self, i: usize, freq: u16) {
        let channel = self.tracks[i].channel;
        if let Some((modifier, target)) = self.tracks[i].slide_next.take() {
            self.start_slide(i, freq, modifier, target);
        }
        let t = &mut self.tracks[i];
        let mut freq = freq;
        if t.perfect_pitch {
            freq = (freq & 0xff00) | (freq as u8).wrapping_add(1) as u16;
        }
        t.freq = freq;
        let (envelope, duty, wave, level) = (t.envelope, t.duty, t.wave, t.wave_level);
        let soft = t.soft.is_some();
        self.route(channel);
        let freq = freq.wrapping_add(self.song.freq_offset) & 0x7ff;
        if channel == ChipChannel::Wave && !soft {
            if let Some(table) = self.song.waves.get(usize::from(wave)) {
                self.synth.set_wave_table(table);
            }
            self.synth.set_wave_level(level);
        } else {
            self.synth.set_envelope(channel, envelope);
            self.synth.set_duty(channel, duty);
        }
        self.synth.trigger(channel, freq);
    }

    fn start_slide(&mut self, i: usize, current: u16, modifier: u8, target: u16) {
        let t = &mut self.tracks[i];
        let frames = t.delay.saturating_sub(u16::from(modifier)).max(1);
        let (down, diff) = if current >= target {
            (true, current - target)
        } else {
            // As the original: borrowing from the wrong byte adds 512 when the low bytes do.
            let extra = if current & 0xff > target & 0xff {
                0x200
            } else {
                0
            };
            (false, target - current + extra)
        };
        let step = diff / frames + 1;
        let rem = (diff % frames) as u8;
        t.slide = Some(Slide {
            target,
            current,
            step: step.min(255) as u8,
            step_frac: rem,
            frac: rem,
            down,
        });
    }

    /// Duty rotation, pitch slides and vibrato on a frame between notes.
    fn effects(&mut self, i: usize) {
        let channel = self.tracks[i].channel;
        if let Some(p) = self.tracks[i].pattern {
            let p = p.rotate_left(2);
            self.tracks[i].pattern = Some(p);
            self.synth.set_duty(channel, p >> 6);
        }
        if channel == ChipChannel::Noise && self.tracks[i].soft.is_none() {
            return;
        }
        if let Some(mut s) = self.tracks[i].slide {
            let next = if s.down {
                let mut f = s.current.wrapping_sub(u16::from(s.step));
                let (doubled, carry) = s.step_frac.overflowing_add(s.step_frac);
                s.step_frac = doubled;
                if carry {
                    f = f.wrapping_sub(1);
                }
                f
            } else {
                let (sum, carry) = s.frac.overflowing_add(s.step_frac);
                s.frac = sum;
                s.current
                    .wrapping_add(u16::from(s.step))
                    .wrapping_add(u16::from(carry))
            };
            let reached = if s.down {
                next < s.target
            } else {
                next > s.target
            };
            if reached {
                self.tracks[i].slide = None;
            } else {
                s.current = next;
                self.tracks[i].slide = Some(s);
                let freq = next.wrapping_add(self.song.freq_offset) & 0x7ff;
                self.synth.set_frequency(channel, freq);
            }
            return;
        }
        let t = &mut self.tracks[i];
        if t.vib_delay > 0 {
            t.vib_delay -= 1;
            return;
        }
        if t.vib_up == 0 && t.vib_down == 0 {
            return;
        }
        if t.vib_counter > 0 {
            t.vib_counter -= 1;
            return;
        }
        t.vib_counter = t.vib_rate;
        let low = t.freq as u8;
        let low = if t.vib_rising {
            t.vib_rising = false;
            low.saturating_sub(t.vib_down)
        } else {
            t.vib_rising = true;
            low.saturating_add(t.vib_up)
        };
        let freq = (t.freq & 0xff00) | u16::from(low);
        let freq = freq.wrapping_add(self.song.freq_offset) & 0x7ff;
        self.synth.set_frequency(channel, freq);
    }

    fn step_drum(&mut self, i: usize) {
        let Some(mut d) = self.tracks[i].drum else {
            return;
        };
        if d.delay > 1 {
            d.delay -= 1;
            self.tracks[i].drum = Some(d);
            return;
        }
        let Some(program) = self.song.drums.get(d.drum) else {
            self.tracks[i].drum = None;
            return;
        };
        for _ in 0..MAX_EVENTS_PER_FRAME {
            let Some(event) = program.get(d.pc).cloned() else {
                self.tracks[i].drum = None;
                return;
            };
            d.pc += 1;
            match event {
                ChipEvent::NoiseNote {
                    length,
                    volume,
                    fade,
                    poly,
                } => {
                    let total = u32::from(d.frac) + u32::from(length) * u32::from(TEMPO_ONE_FRAME);
                    d.frac = (total & 0xff) as u8;
                    let delay = ((total >> 8) & 0xff) as u16;
                    d.delay = if delay == 0 { 256 } else { delay };
                    self.tracks[i].drum = Some(d);
                    self.noise_note(volume, fade, poly);
                    return;
                }
                ChipEvent::Ret => {
                    self.tracks[i].drum = None;
                    return;
                }
                _ => {}
            }
        }
        self.tracks[i].drum = None;
    }

    /// Where the song's loop is, in frames: `(intro, period)`. Runs a copy of the sequencer
    /// ahead (no samples) until every track has ended or gone round its endless loop twice.
    /// `None` when no track loops forever.
    pub fn find_loop(song: &ChipSong) -> Option<(u64, u64)> {
        let mut p = ChipPlayer::new(song.clone(), 8_000);
        for t in &mut p.tracks {
            t.seen = vec![u64::MAX; song.events.len()];
        }
        while p.frame < MAX_FRAMES {
            let done = p.tracks.iter().all(|t| !t.active || t.jumps[1].is_some());
            if done {
                break;
            }
            p.step_frame();
        }
        let mut intro = 0u64;
        let mut period: Option<u64> = None;
        let mut longest = 0u64;
        for t in &p.tracks {
            match t.jumps {
                [Some(a), Some(b)] if b > a => {
                    let len = b - a;
                    // The loop starts when its first event first ran, if the first round took
                    // as long as later ones (within a frame of carried tempo fraction);
                    // otherwise at the first jump back.
                    let first = t
                        .loop_target
                        .and_then(|target| t.seen.get(target).copied())
                        .filter(|&f| f <= a && (a - f).abs_diff(len) <= 1)
                        .unwrap_or(a);
                    intro = intro.max(first);
                    longest = longest.max(len);
                    period = Some(match period {
                        None => len,
                        Some(q) => lcm(q, len),
                    });
                }
                _ => {
                    if let Some(end) = t.ended {
                        intro = intro.max(end);
                    }
                }
            }
        }
        let period = period?;
        // Tracks whose loops do not line up within a few rounds use the longest loop.
        let period = if period > longest * 4 || intro + period > MAX_FRAMES {
            longest
        } else {
            period
        };
        Some((intro, period))
    }
}

fn lcm(a: u64, b: u64) -> u64 {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    a.checked_div(x).map_or(0, |q| q.saturating_mul(b))
}

/// A song played into PCM.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderedSong {
    /// Interleaved stereo.
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    /// The frame (sample pair) the loop body starts at, for a song that loops forever; the
    /// body runs to the end of `samples`.
    pub loop_start: Option<usize>,
}

impl RenderedSong {
    /// Sample frames (pairs).
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    pub fn seconds(&self) -> f32 {
        self.frames() as f32 / self.sample_rate.max(1) as f32
    }
}

/// Renders `song` at `sample_rate`: a song with an endless loop as its intro and one round of
/// the loop, anything else to its end and until it falls silent (at most two seconds more).
pub fn render_song(song: &ChipSong, sample_rate: u32) -> Result<RenderedSong, ChipSongError> {
    song.validate()?;
    let mut p = ChipPlayer::new(song.clone(), sample_rate);
    let rate = p.synth.sample_rate();
    let mut samples = Vec::new();
    match ChipPlayer::find_loop(song) {
        Some((intro, period)) => {
            let end = intro + period;
            let mut loop_start = None;
            loop {
                if p.at_frame() {
                    if p.frame == intro && loop_start.is_none() {
                        loop_start = Some(samples.len() / 2);
                    }
                    if p.frame == end {
                        break;
                    }
                }
                let (l, r) = p.sample();
                samples.push(l);
                samples.push(r);
            }
            Ok(RenderedSong {
                samples,
                sample_rate: rate,
                loop_start,
            })
        }
        None => {
            let mut tail_from: Option<u64> = None;
            loop {
                if p.at_frame() {
                    if p.frame >= MAX_FRAMES {
                        break;
                    }
                    if p.ended() {
                        let from = *tail_from.get_or_insert(p.frame);
                        if !p.audible() || p.frame >= from + MAX_TAIL_FRAMES {
                            break;
                        }
                    }
                }
                let (l, r) = p.sample();
                samples.push(l);
                samples.push(r);
            }
            Ok(RenderedSong {
                samples,
                sample_rate: rate,
                loop_start: None,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn track(channel: ChipChannel, start: u32) -> ChipTrack {
        ChipTrack {
            channel,
            start,
            tempo: None,
        }
    }

    /// Two pulse tracks and a wave track, each looping a bar forever after a one-note intro,
    /// and drums.
    fn tune() -> ChipSong {
        use ChipEvent::*;
        let mut s = ChipSong::new("tune");
        s.tempo = 160;
        s.events = vec![
            // 0: pulse 1
            Volume { left: 7, right: 7 },
            Duty(2),
            NoteType {
                speed: 12,
                volume: 12,
                fade: 3,
            },
            Octave(3),
            Note {
                pitch: 11,
                length: 4,
            },
            // 5: loop body
            Octave(4),
            Note {
                pitch: 0,
                length: 2,
            },
            Note {
                pitch: 2,
                length: 4,
            },
            Rest { length: 2 },
            Loop {
                count: 0,
                target: 5,
            },
            // 10: pulse 2, with vibrato and a call
            Duty(1),
            Vibrato {
                delay: 4,
                depth: 2,
                rate: 2,
            },
            NoteType {
                speed: 12,
                volume: 10,
                fade: 2,
            },
            Octave(5),
            Note {
                pitch: 7,
                length: 4,
            },
            // 15
            Call(17),
            Loop {
                count: 0,
                target: 15,
            },
            // 17: subroutine, played twice by a counted loop
            Note {
                pitch: 4,
                length: 2,
            },
            Note {
                pitch: 2,
                length: 3,
            },
            Loop {
                count: 2,
                target: 17,
            },
            Rest { length: 1 },
            Ret,
            // 22: wave
            NoteType {
                speed: 12,
                volume: 1,
                fade: 0,
            },
            Octave(4),
            Note {
                pitch: 7,
                length: 4,
            },
            // 25
            Note {
                pitch: 4,
                length: 10,
            },
            Loop {
                count: 0,
                target: 25,
            },
            // 27: noise
            Speed(12),
            DrumNote { drum: 0, length: 4 },
            // 29
            DrumNote { drum: 0, length: 2 },
            DrumNote { drum: 1, length: 8 },
            Loop {
                count: 0,
                target: 29,
            },
        ];
        s.tracks = vec![
            track(ChipChannel::Pulse1, 0),
            track(ChipChannel::Pulse2, 10),
            track(ChipChannel::Wave, 22),
            track(ChipChannel::Noise, 27),
        ];
        // A computed triangle, 0 up to 15 and back down (AUD-14: no third party's wave data).
        s.waves = vec![std::array::from_fn(|i| {
            let i = i as u8;
            if i < 16 {
                i
            } else {
                31 - i
            }
        })];
        // Drums chosen for this test (VER-22: no third party's drum kit): a short tick, and a
        // longer hit that falls to a softer tail.
        s.drums = vec![
            vec![
                NoiseNote {
                    length: 2,
                    volume: 10,
                    fade: 2,
                    poly: 0x24,
                },
                Ret,
            ],
            vec![
                NoiseNote {
                    length: 4,
                    volume: 9,
                    fade: 3,
                    poly: 0x45,
                },
                NoiseNote {
                    length: 2,
                    volume: 5,
                    fade: 1,
                    poly: 0x56,
                },
                Ret,
            ],
        ];
        s
    }

    #[test]
    fn note_table_is_equal_tempered() {
        for (i, register) in NOTE_TABLE.iter().enumerate() {
            assert_eq!(
                register >> 11,
                0b11111,
                "note {i}: the top five bits are set"
            );
            // C2 is 33 semitones below A4.
            let f = 440.0 * 2f64.powf((i as f64 - 33.0) / 12.0);
            let want = 2048.0 - 131072.0 / f;
            let got = f64::from(register & 0x7ff);
            assert!((got - want).abs() <= 1.0, "note {i}: {got} against {want}");
        }
    }

    fn hash(samples: &[f32]) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for s in samples {
            for b in s.to_bits().to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x100_0000_01b3);
            }
        }
        h
    }

    #[test]
    fn notes_map_to_the_pitch_table() {
        // Octave 4 A: 0xFB58 >> 3 = 0xFF6B, + 0x800 = 0x76B = 1899, about 880 Hz.
        assert_eq!(note_frequency(9, 4), 1899);
        let hz = crate::chip::pulse_hz(note_frequency(9, 4));
        assert!((hz - 880.0).abs() < 2.0, "{hz}");
        // An octave up halves the distance from 2048 (rounding up, as the shift does).
        let (low, high) = (2048 - note_frequency(0, 4), 2048 - note_frequency(0, 5));
        assert_eq!(high, low.div_ceil(2));
    }

    #[test]
    fn note_lengths_carry_the_tempo_fraction() {
        // Speed 12 at tempo 160: 12 * 160 / 256 = 7.5 frames a unit, so one-unit notes take
        // 7 and 8 frames in turn.
        let mut s = ChipSong::new("t");
        s.tempo = 160;
        s.events = vec![
            ChipEvent::NoteType {
                speed: 12,
                volume: 10,
                fade: 0,
            },
            ChipEvent::Note {
                pitch: 0,
                length: 1,
            },
            ChipEvent::Loop {
                count: 0,
                target: 1,
            },
        ];
        s.tracks = vec![track(ChipChannel::Pulse1, 0)];
        let mut p = ChipPlayer::new(s, RATE);
        let mut starts = Vec::new();
        for f in 0..40 {
            let before = p.tracks[0].delay;
            p.step_frame();
            if before <= 1 {
                starts.push(f);
            }
        }
        let gaps: Vec<u64> = starts.windows(2).map(|w| w[1] - w[0]).collect();
        assert_eq!(&gaps[..4], &[7, 8, 7, 8], "{starts:?}");
    }

    #[test]
    fn counted_loops_repeat_and_calls_return() {
        let song = tune();
        let mut p = ChipPlayer::new(song, RATE);
        // Pulse 2: G, then (E D) twice, a rest, then back to the call.
        let mut pcs = Vec::new();
        for _ in 0..400 {
            let before = p.tracks[1].delay;
            p.step_frame();
            if before <= 1 {
                pcs.push(p.tracks[1].pc - 1);
            }
        }
        assert_eq!(&pcs[..7], &[14, 17, 18, 17, 18, 20, 17], "{pcs:?}");
    }

    #[test]
    fn the_loop_is_found_and_the_render_loops_there() {
        let song = tune();
        let (intro, period) = ChipPlayer::find_loop(&song).unwrap();
        // Units at 7.5 frames: pulse 1's intro is 4 units (30 frames) and its body 8 (60);
        // pulse 2's 4 then 11 (82.5, so 82 or 83); the wave's 4 then 10 (75).
        assert!(intro >= 30, "{intro}");
        assert!(period >= 60, "{period}");
        let r = render_song(&song, RATE).unwrap();
        let start = r.loop_start.unwrap();
        let expect = (intro as f64 * f64::from(FRAME_CLOCKS) / f64::from(CHIP_CLOCK_HZ)
            * f64::from(RATE)) as usize;
        assert!(start.abs_diff(expect) <= 1, "{start} vs {expect}");
        let seconds = (intro + period) as f32 * FRAME_CLOCKS as f32 / CHIP_CLOCK_HZ as f32;
        assert!((r.seconds() - seconds).abs() < 0.01);
        let peak = r.samples.iter().fold(0.0f32, |p, s| p.max(s.abs()));
        assert!(peak > 0.05 && peak <= 1.0, "{peak}");
    }

    #[test]
    fn a_one_shot_sound_ends_when_it_falls_silent() {
        let mut s = ChipSong::new("blip");
        s.events = vec![
            ChipEvent::Duty(2),
            ChipEvent::SquareNote {
                length: 4,
                volume: 9,
                fade: 1,
                frequency: 1984,
            },
            ChipEvent::Ret,
        ];
        s.tracks = vec![ChipTrack {
            channel: ChipChannel::Pulse1,
            start: 0,
            tempo: Some(256),
        }];
        let r = render_song(&s, RATE).unwrap();
        assert_eq!(r.loop_start, None);
        // Four frames of note, then volume 9 falling a step every 64th: about 0.2 s.
        assert!(r.seconds() > 0.15 && r.seconds() < 0.3, "{}", r.seconds());
    }

    #[test]
    fn rendering_is_deterministic() {
        let song = tune();
        let whole = render_song(&song, RATE).unwrap();
        let again = render_song(&song, RATE).unwrap();
        assert_eq!(hash(&whole.samples), hash(&again.samples));
        // In small pieces, the player makes the same samples.
        let mut p = ChipPlayer::new(song, RATE);
        let mut pieces = vec![0.0; whole.samples.len()];
        for chunk in pieces.chunks_mut(2 * 37) {
            p.render(chunk);
        }
        assert_eq!(hash(&pieces), hash(&whole.samples));
    }

    /// A version 1 song with the pulse effects `tune` lacks: a glide, a sweep, a duty pattern,
    /// panning, perfect pitch and raw notes.
    fn effects_song() -> ChipSong {
        use ChipEvent::*;
        let mut s = ChipSong::new("effects");
        s.version = 1;
        s.events = vec![
            // 0: pulse 1
            NoteType {
                speed: 6,
                volume: 13,
                fade: 1,
            },
            Octave(4),
            PitchSlide {
                length: 3,
                octave: 5,
                pitch: 4,
            },
            Note {
                pitch: 0,
                length: 6,
            },
            Sweep {
                period: 2,
                shift: -3,
            },
            // 5
            Note {
                pitch: 9,
                length: 4,
            },
            Sweep {
                period: 0,
                shift: 0,
            },
            TogglePerfectPitch,
            Note {
                pitch: 5,
                length: 4,
            },
            SquareNote {
                length: 4,
                volume: 11,
                fade: 2,
                frequency: 1800,
            },
            // 10
            Ret,
            // 11: pulse 2
            DutyPattern([0, 1, 2, 3]),
            Panning {
                left: 0b0010,
                right: 0b0011,
            },
            NoteType {
                speed: 6,
                volume: 9,
                fade: -2,
            },
            Octave(3),
            // 15
            Note {
                pitch: 7,
                length: 12,
            },
            Rest { length: 2 },
            Ret,
        ];
        s.tracks = vec![
            track(ChipChannel::Pulse1, 0),
            track(ChipChannel::Pulse2, 11),
        ];
        s
    }

    /// Songs written before soft voices (AUD-25), saved as version 1, load and render as they
    /// did: the hash was recorded on the build before the format's version went up.
    #[test]
    fn old_songs_render_the_same() {
        let mut tune = tune();
        tune.version = 1;
        let mut all = Vec::new();
        for song in [tune, effects_song()] {
            let text = song.to_ron().unwrap();
            let loaded = ChipSong::from_ron(&text).unwrap();
            assert_eq!(loaded.version, 1);
            all.extend(render_song(&loaded, RATE).unwrap().samples);
        }
        assert_eq!(hash(&all), OLD_SONGS_HASH, "{:#x}", hash(&all));
    }

    const OLD_SONGS_HASH: u64 = 0x9b8e_6055_7317_c13e;

    #[test]
    fn songs_round_trip_through_ron_and_bad_jumps_are_refused() {
        let song = tune();
        let text = song.to_ron().unwrap();
        assert_eq!(ChipSong::from_ron(&text).unwrap(), song);
        let mut bad = song.clone();
        bad.events.push(ChipEvent::Call(999));
        assert!(matches!(bad.validate(), Err(ChipSongError::Invalid { .. })));
        let mut old = song;
        old.version = 99;
        assert_eq!(old.validate(), Err(ChipSongError::Version(99)));
    }
}
