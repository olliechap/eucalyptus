//! Music that follows the game (AUD-08): the authored [`MusicSet`] and the [`MusicState`] that
//! plays it.
//!
//! A set has **states** ("calm", "battle"); a state plays **segments** one after another; a
//! segment is a number of bars at a tempo, made of **layers** that play together and that the
//! game's intensity fades in and out. A change of state waits for the next beat, bar or segment
//! end, and a **stinger** is a short piece played once over the top.
//!
//! This half runs on the game thread and only plans: [`MusicState::advance`] turns the clock and
//! the game's requests into voices to start on exact frames, a little ahead of time, and the
//! audio thread plays them there. Every position is counted from where its segment started, so
//! layers never drift apart and a late frame of the game does not move the beat.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::event::piecewise;
use crate::{db_to_gain, AudioError, MusicStateId, StingerId};

/// The music set format this build reads.
pub const MUSIC_SET_VERSION: u16 = 1;

/// How long before it is due a change of state or a stinger is handed to the audio thread. Until
/// then the game can still change its mind.
const COMMIT_S: f64 = 0.2;
/// The same for the next segment of the state that plays: early enough to open its streams.
const LOOK_AHEAD_S: f64 = 0.5;
/// The shortest a segment lasts, whatever its media.
const MIN_SEGMENT_S: f64 = 0.1;
/// Stingers waiting for their beat; more are refused.
const MAX_WAITING_STINGERS: usize = 8;
const MAX_FADE_MS: u32 = 60_000;
/// A layer's level follows the intensity in steps no smaller than this.
const LEVEL_STEP: f32 = 0.004;

// -------------------------------------------------------------------- authored data

/// When a change happens.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Quantise {
    /// At once.
    Immediate,
    /// On the next beat.
    Beat,
    /// On the next bar line.
    #[default]
    Bar,
    /// When the segment that plays ends.
    SegmentEnd,
}

/// A segment's tempo: beats a minute and beats a bar, and where they change.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct TempoMap {
    pub bpm: f32,
    #[serde(default = "four")]
    pub beats_per_bar: u16,
    /// Changes at later bars, in order.
    #[serde(default)]
    pub changes: Vec<TempoChange>,
}

/// A new tempo from a bar line on.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct TempoChange {
    /// The bar it starts at; the segment's first bar is 0.
    pub bar: u32,
    pub bpm: f32,
    #[serde(default = "four")]
    pub beats_per_bar: u16,
}

fn four() -> u16 {
    4
}

/// One of the parts of a segment that play together.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct MusicLayer {
    pub media: String,
    #[serde(default)]
    pub volume_db: f32,
    /// `(intensity, level)` points sorted by intensity, both 0 to 1: how loud the layer is as the
    /// intensity moves. Empty is always full.
    #[serde(default)]
    pub level: Vec<[f32; 2]>,
    /// How long the layer takes to come up to a new level, and to fall to one.
    #[serde(default = "fade_in")]
    pub fade_in_ms: u32,
    #[serde(default = "fade_out")]
    pub fade_out_ms: u32,
}

fn fade_in() -> u32 {
    500
}

fn fade_out() -> u32 {
    1500
}

/// A stretch of music: its layers, its tempo and its length.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct MusicSegment {
    pub name: String,
    pub tempo: TempoMap,
    /// How many bars it lasts. 0 lasts as long as its longest layer. What a layer holds past the
    /// last bar, such as a reverb's tail, plays on over what follows.
    #[serde(default)]
    pub bars: u32,
    pub layers: Vec<MusicLayer>,
    /// When a layer starts to move to a new level.
    #[serde(default = "at_once")]
    pub layer_changes: Quantise,
}

fn at_once() -> Quantise {
    Quantise::Immediate
}

/// What a state does after its last segment.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub enum MusicEnd {
    /// Plays its segments again from the first.
    #[default]
    Loop,
    /// Plays again from this one, so the ones before it are an intro.
    LoopFrom(usize),
    /// Goes on to another state.
    Then(String),
    /// Falls silent.
    Stop,
}

/// Music for one situation in the game.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct MusicStateDef {
    pub name: String,
    /// The segments it plays, by name, in order.
    pub segments: Vec<String>,
    #[serde(default)]
    pub end: MusicEnd,
}

/// How one state gives way to another. The most exact match is used: both names, then `to`
/// alone, then `from` alone, then neither.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct MusicTransition {
    /// The state left; `None` is any, and silence.
    #[serde(default)]
    pub from: Option<String>,
    /// The state entered; `None` is any, and silence.
    #[serde(default)]
    pub to: Option<String>,
    /// A segment played once between the two.
    #[serde(default)]
    pub via: Option<String>,
    /// The fades of the music left and the music entered, both from the moment of the change.
    #[serde(default = "change_fade_out")]
    pub fade_out_ms: u32,
    #[serde(default)]
    pub fade_in_ms: u32,
}

fn change_fade_out() -> u32 {
    100
}

/// A short piece played once over the music.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Stinger {
    pub name: String,
    pub media: String,
    #[serde(default)]
    pub volume_db: f32,
    /// What it waits for.
    #[serde(default = "on_the_beat")]
    pub quantise: Quantise,
    /// How far the layers drop while it plays, in dB, and how fast they go down and come back.
    /// They are back up when it ends, or later for a stinger shorter than two releases: they stay
    /// down for the first half of it at least.
    #[serde(default)]
    pub duck_db: f32,
    #[serde(default = "duck_attack")]
    pub duck_attack_ms: u32,
    #[serde(default = "fade_in")]
    pub duck_release_ms: u32,
}

fn on_the_beat() -> Quantise {
    Quantise::Beat
}

fn duck_attack() -> u32 {
    50
}

/// A game's music, loaded together (`.ron`). Media are named here and loaded by the game.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct MusicSet {
    pub version: u16,
    pub name: String,
    #[serde(default)]
    pub segments: Vec<MusicSegment>,
    #[serde(default)]
    pub states: Vec<MusicStateDef>,
    #[serde(default)]
    pub transitions: Vec<MusicTransition>,
    #[serde(default)]
    pub stingers: Vec<Stinger>,
}

impl MusicSet {
    pub fn from_ron(text: &str) -> Result<Self, AudioError> {
        let set: Self = euc_reflect::from_ron(text)
            .map_err(|err| AudioError::BankLoad("?".into(), err.to_string()))?;
        set.validate()?;
        Ok(set)
    }

    pub fn to_ron(&self) -> Result<String, AudioError> {
        euc_reflect::to_ron(self)
            .map_err(|err| AudioError::BankLoad(self.name.clone(), err.to_string()))
    }

    /// Every media name the set plays, sorted.
    pub fn media(&self) -> BTreeSet<String> {
        self.segments
            .iter()
            .flat_map(|s| s.layers.iter().map(|l| l.media.clone()))
            .chain(self.stingers.iter().map(|s| s.media.clone()))
            .collect()
    }

    /// Checks that every name the set refers to is in it and every number is one it can play.
    pub fn validate(&self) -> Result<(), AudioError> {
        self.check()
            .map_err(|msg| AudioError::BankLoad(self.name.clone(), msg))
    }

    fn check(&self) -> Result<(), String> {
        if self.version > MUSIC_SET_VERSION {
            return Err(format!(
                "music set version {} is newer than this build reads",
                self.version
            ));
        }
        let mut segments = BTreeSet::new();
        for segment in &self.segments {
            let name = &segment.name;
            if !segments.insert(name.as_str()) {
                return Err(format!("two segments are named {name}"));
            }
            segment
                .check()
                .map_err(|msg| format!("segment {name}: {msg}"))?;
        }
        let mut ids = BTreeSet::new();
        for state in &self.states {
            if !ids.insert(MusicStateId::from_name(&state.name)) {
                return Err(format!("two states are named {}", state.name));
            }
        }
        let known = |name: &str| ids.contains(&MusicStateId::from_name(name));
        for state in &self.states {
            let fail = |msg: String| Err(format!("state {}: {msg}", state.name));
            if state.segments.is_empty() {
                return fail("it has no segments".into());
            }
            for name in &state.segments {
                if !segments.contains(name.as_str()) {
                    return fail(format!("no segment named {name}"));
                }
            }
            match &state.end {
                MusicEnd::LoopFrom(from) if *from >= state.segments.len() => {
                    return fail(format!("it has no segment {from} to loop from"));
                }
                MusicEnd::Then(next) if !known(next) => {
                    return fail(format!("no state named {next}"));
                }
                _ => {}
            }
        }
        for t in &self.transitions {
            for name in [&t.from, &t.to].into_iter().flatten() {
                if !known(name) {
                    return Err(format!("a transition names no state {name}"));
                }
            }
            if let Some(via) = &t.via
                && !segments.contains(via.as_str())
            {
                return Err(format!("a transition names no segment {via}"));
            }
            check_fades(&[t.fade_in_ms, t.fade_out_ms])?;
        }
        let mut ids = BTreeSet::new();
        for s in &self.stingers {
            if !ids.insert(StingerId::from_name(&s.name)) {
                return Err(format!("two stingers are named {}", s.name));
            }
            if !s.volume_db.is_finite() || !s.duck_db.is_finite() || s.duck_db < 0.0 {
                return Err(format!(
                    "stinger {}: its volume must be a number and its duck 0 dB or more",
                    s.name
                ));
            }
            check_fades(&[s.duck_attack_ms, s.duck_release_ms])?;
        }
        Ok(())
    }
}

fn check_fades(fades: &[u32]) -> Result<(), String> {
    match fades.iter().find(|&&ms| ms > MAX_FADE_MS) {
        Some(ms) => Err(format!("a fade of {ms} ms is longer than {MAX_FADE_MS} ms")),
        None => Ok(()),
    }
}

impl MusicSegment {
    fn check(&self) -> Result<(), String> {
        let tempo = |bpm: f32, beats: u16| {
            if (1.0..=1000.0).contains(&bpm) && (1..=64).contains(&beats) {
                Ok(())
            } else {
                Err(format!(
                    "a tempo of {bpm} beats a minute, {beats} a bar, is not 1 to 1000 and 1 to 64"
                ))
            }
        };
        tempo(self.tempo.bpm, self.tempo.beats_per_bar)?;
        let mut last = 0;
        for change in &self.tempo.changes {
            tempo(change.bpm, change.beats_per_bar)?;
            if change.bar <= last {
                return Err("tempo changes must be at later and later bars, after bar 0".into());
            }
            last = change.bar;
        }
        if self.layers.is_empty() {
            return Err("it has no layers".into());
        }
        for layer in &self.layers {
            check_fades(&[layer.fade_in_ms, layer.fade_out_ms])?;
            let sorted = layer.level.windows(2).all(|w| w[0][0] <= w[1][0]);
            let finite = layer.level.iter().flatten().all(|v| v.is_finite());
            if !layer.volume_db.is_finite() || !finite || !sorted {
                return Err(format!(
                    "layer {}: its volume and levels must be numbers, sorted by intensity",
                    layer.media
                ));
            }
        }
        Ok(())
    }
}

// -------------------------------------------------------------------- levels over time

/// A straight fade between two levels, in frames of the audio clock.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fade {
    at: u64,
    frames: u32,
    from: f32,
    to: f32,
}

impl Fade {
    fn value(&self, frame: u64) -> f32 {
        let gone = frame.saturating_sub(self.at);
        if frame >= self.at && gone >= u64::from(self.frames) {
            self.to
        } else {
            self.from + (self.to - self.from) * (gone as f32 / self.frames.max(1) as f32)
        }
    }
}

/// A music voice's level at every frame: the fade in force, and the one that takes over from it.
/// Both threads work it out from the clock alone, so they always agree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Level {
    now: Fade,
    next: Fade,
}

impl Level {
    /// Silent until `at`, then up to `to` over `frames`.
    fn enter(at: u64, frames: u32, to: f32) -> Self {
        let silent = Fade {
            at: 0,
            frames: 0,
            from: 0.0,
            to: 0.0,
        };
        Self {
            now: silent,
            next: Fade {
                at,
                frames,
                from: 0.0,
                to,
            },
        }
    }

    pub(crate) fn value(&self, frame: u64) -> f32 {
        if frame >= self.next.at {
            self.next.value(frame)
        } else {
            self.now.value(frame)
        }
    }

    /// Fades to `to` from `at` on, from wherever the level is then. A fade that has not begun by
    /// `now` is dropped.
    fn fade(&mut self, now: u64, at: u64, to: f32, frames: u32) {
        if self.next.at <= now {
            self.now = self.next;
        }
        self.next = Fade {
            at,
            frames,
            from: self.now.value(at),
            to,
        };
    }
}

// -------------------------------------------------------------------- the beat

/// A stretch of a segment at one tempo, in seconds from the segment's start.
#[derive(Clone, Copy, Debug)]
struct Stretch {
    start: f64,
    bar: u32,
    beat_s: f64,
    beats: u16,
}

impl Stretch {
    fn bar_s(&self) -> f64 {
        self.beat_s * f64::from(self.beats)
    }
}

/// A tempo map laid out in time.
#[derive(Clone, Debug)]
struct Grid(Vec<Stretch>);

impl Grid {
    fn new(tempo: &TempoMap) -> Self {
        let mut grid = vec![Stretch {
            start: 0.0,
            bar: 0,
            beat_s: 60.0 / f64::from(tempo.bpm),
            beats: tempo.beats_per_bar,
        }];
        for change in &tempo.changes {
            let last = grid[grid.len() - 1];
            grid.push(Stretch {
                start: last.start + f64::from(change.bar - last.bar) * last.bar_s(),
                bar: change.bar,
                beat_s: 60.0 / f64::from(change.bpm),
                beats: change.beats_per_bar,
            });
        }
        Self(grid)
    }

    /// The stretch `s` seconds in falls in.
    fn stretch(&self, s: f64) -> usize {
        // A hair early still counts as the bar line it was aimed at.
        let after = self.0.partition_point(|x| x.start <= s + 1e-6);
        after.max(1) - 1
    }

    fn bar_at(&self, bar: u32) -> f64 {
        let after = self.0.partition_point(|x| x.bar <= bar);
        let x = self.0[after.max(1) - 1];
        x.start + f64::from(bar - x.bar) * x.bar_s()
    }

    /// The last beat or bar line at or before `s`, and the first after that one.
    fn around(&self, s: f64, bars: bool) -> (f64, f64) {
        let index = self.stretch(s);
        let x = self.0[index];
        let step = if bars { x.bar_s() } else { x.beat_s };
        let steps = ((s - x.start) / step + 1e-6).floor().max(0.0);
        let next = x.start + (steps + 1.0) * step;
        let limit = self.0.get(index + 1).map_or(f64::INFINITY, |n| n.start);
        (x.start + steps * step, next.min(limit))
    }

    fn position(&self, s: f64) -> MusicPosition {
        let s = s.max(0.0);
        let x = self.0[self.stretch(s)];
        let beats = ((s - x.start) / x.beat_s + 1e-6).max(0.0);
        let whole = beats.floor();
        let per_bar = f64::from(x.beats);
        MusicPosition {
            bar: x.bar + (whole / per_bar) as u32,
            beat: (whole % per_bar) as u16,
            phase: (beats - whole) as f32,
            beats_per_bar: x.beats,
        }
    }
}

/// Where in its segment the music is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct MusicPosition {
    /// The bar, counted from 0 at the segment's start.
    pub bar: u32,
    /// The beat in the bar, from 0.
    pub beat: u16,
    /// How far through the beat, 0 to 1.
    pub phase: f32,
    pub beats_per_bar: u16,
}

// -------------------------------------------------------------------- playing

/// What the engine does for the music.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Action {
    Start {
        key: u64,
        media: String,
        volume: f32,
        start_frame: u64,
        level: Level,
        /// A stinger, which plays over the layers on its own bus.
        over: bool,
    },
    Level {
        key: u64,
        level: Level,
    },
    Stop {
        key: u64,
    },
}

type MediaSeconds<'a> = &'a dyn Fn(&str) -> Option<f64>;

/// The clock at one update.
#[derive(Clone, Copy)]
struct Clock {
    now: u64,
    rate: f64,
    /// Nothing is planned for before this frame.
    soonest: f64,
    /// How far ahead, in frames, changes and segments are handed over.
    commit: f64,
    look_ahead: f64,
}

impl Clock {
    fn frames(&self, ms: u32) -> u32 {
        (f64::from(ms) * self.rate / 1000.0) as u32
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    /// The segment of this index in the set, between two states.
    Via(usize),
    /// The state's segment at this place in its list.
    At(usize),
}

#[derive(Clone, Debug)]
struct Voice {
    key: u64,
    /// Its place in the segment's layers.
    layer: usize,
    level: Level,
    target: f32,
    /// When its media runs out.
    ends: f64,
}

/// One segment, playing or about to.
#[derive(Clone, Debug)]
struct Playing {
    /// The state it belongs to, by index.
    state: usize,
    step: Step,
    segment: usize,
    start: f64,
    end: f64,
    voices: Vec<Voice>,
    /// It enters by a change of state rather than by the one before it ending.
    change: bool,
    /// Falls silent here, with nothing after it.
    stops: Option<f64>,
    /// It was asked to, rather than its state ending there by itself, which a request replaces.
    stop_asked: bool,
}

impl Playing {
    /// The line in the segment's grid to change on, as frames of the clock: the first at or
    /// after the soonest that can be planned, or the one nearest `aim`. `None` waits for the
    /// next segment.
    fn line(
        &self,
        grid: &Grid,
        clock: &Clock,
        quantise: Quantise,
        aim: Option<u64>,
    ) -> Option<f64> {
        let aim = aim.map(|a| a as f64);
        let from = clock.soonest.max(self.start);
        let at = match quantise {
            Quantise::Immediate => aim.unwrap_or(from).max(from),
            Quantise::SegmentEnd => self.end,
            Quantise::Beat | Quantise::Bar => {
                let around = |frame: f64| {
                    let s = (frame - self.start) / clock.rate;
                    let (before, after) = grid.around(s, quantise == Quantise::Bar);
                    let frames = |s: f64| (self.start + s * clock.rate).min(self.end);
                    (frames(before), frames(after))
                };
                // A line within a frame of the soonest is on it.
                let first = |frame: f64| match around(frame) {
                    (before, _) if before >= frame - 1.0 => before,
                    (_, after) => after,
                };
                match aim {
                    Some(aim) if aim > from => {
                        let (before, after) = around(aim);
                        if before >= from && aim - before <= after - aim {
                            before
                        } else {
                            after
                        }
                    }
                    _ => first(from),
                }
            }
        };
        // An aim nearer to a line past the end than to the end itself is the next segment's.
        let last = grid.0[grid.0.len() - 1];
        let unit = match quantise {
            Quantise::Immediate => 0.0,
            Quantise::Beat => last.beat_s * clock.rate,
            Quantise::Bar => last.bar_s() * clock.rate,
            Quantise::SegmentEnd => self.end - self.start,
        };
        let beyond = aim.is_some_and(|a| a > self.end + unit / 2.0);
        (at <= self.end && at >= clock.soonest - 1.0 && !beyond).then_some(at)
    }
}

/// A change of state that has been asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Request {
    /// `None` is silence.
    to: Option<MusicStateId>,
    quantise: Quantise,
    /// How long from the request to aim for, until the next update turns it into `aim`.
    delay_s: f32,
    aim: Option<u64>,
    /// Overrides the transition's fade-out.
    fade_out_ms: Option<u32>,
}

/// The layers' drop while a stinger plays.
#[derive(Clone, Copy, Debug)]
struct Duck {
    level: Level,
    ends: u64,
}

/// A loaded set, with its names looked up.
#[derive(Debug)]
struct Loaded {
    set: MusicSet,
    grids: Vec<Grid>,
    segments: BTreeMap<String, usize>,
    states: BTreeMap<MusicStateId, usize>,
    stingers: BTreeMap<StingerId, usize>,
}

impl Loaded {
    fn new(set: &MusicSet) -> Self {
        let index = |names: Vec<&String>| -> BTreeMap<String, usize> {
            names.into_iter().cloned().zip(0..).collect()
        };
        Self {
            grids: set.segments.iter().map(|s| Grid::new(&s.tempo)).collect(),
            segments: index(set.segments.iter().map(|s| &s.name).collect()),
            states: (set.states.iter().zip(0..))
                .map(|(s, i)| (MusicStateId::from_name(&s.name), i))
                .collect(),
            stingers: (set.stingers.iter().zip(0..))
                .map(|(s, i)| (StingerId::from_name(&s.name), i))
                .collect(),
            set: set.clone(),
        }
    }

    fn state_id(&self, state: usize) -> MusicStateId {
        MusicStateId::from_name(&self.set.states[state].name)
    }

    fn segment_of(&self, state: usize, step: Step) -> usize {
        match step {
            Step::Via(segment) => segment,
            Step::At(i) => self.segments[&self.set.states[state].segments[i]],
        }
    }

    /// How `from` gives way to `to`: the segment between, the fade-out and the fade-in, in ms.
    fn transition(&self, from: Option<usize>, to: Option<usize>) -> (Option<usize>, u32, u32) {
        let name = |state: Option<usize>| state.map(|s| self.set.states[s].name.as_str());
        let (from, to) = (name(from), name(to));
        let score = |t: &MusicTransition| -> Option<u8> {
            let side = |rule: &Option<String>, state: Option<&str>, worth: u8| match rule {
                None => Some(0),
                Some(_) if rule.as_deref() == state => Some(worth),
                Some(_) => None,
            };
            Some(side(&t.to, to, 2)? + side(&t.from, from, 1)?)
        };
        let mut best: Option<(u8, &MusicTransition)> = None;
        for t in &self.set.transitions {
            if let Some(s) = score(t)
                && best.is_none_or(|(b, _)| s > b)
            {
                best = Some((s, t));
            }
        }
        match best {
            Some((_, t)) => (
                t.via.as_ref().map(|via| self.segments[via]),
                t.fade_out_ms,
                t.fade_in_ms,
            ),
            None => (None, change_fade_out(), 0),
        }
    }

    /// What follows `state`'s `step` when nothing is asked for.
    fn after(&self, state: usize, step: Step) -> Option<(usize, Step)> {
        let def = &self.set.states[state];
        let next = match step {
            Step::Via(_) => 0,
            Step::At(i) => i + 1,
        };
        if next < def.segments.len() {
            return Some((state, Step::At(next)));
        }
        match &def.end {
            MusicEnd::Loop => Some((state, Step::At(0))),
            MusicEnd::LoopFrom(from) => Some((state, Step::At(*from))),
            MusicEnd::Then(to) => {
                let to = self.states[&MusicStateId::from_name(to)];
                Some((to, self.first(Some(state), to)))
            }
            MusicEnd::Stop => None,
        }
    }

    /// Where `to` begins when it is entered from `from`.
    fn first(&self, from: Option<usize>, to: usize) -> Step {
        match self.transition(from, Some(to)).0 {
            Some(via) => Step::Via(via),
            None => Step::At(0),
        }
    }

    fn target(&self, segment: usize, layer: usize, intensity: f32) -> f32 {
        let level = piecewise(
            &self.set.segments[segment].layers[layer].level,
            intensity,
            1.0,
        );
        level.clamp(0.0, 1.0)
    }
}

/// The game's music as it plays: ask it for a state, move its intensity, play a stinger. Get it
/// from [`AudioEngine::music_mut`](crate::AudioEngine::music_mut) once a
/// [`MusicSet`] is loaded with [`AudioEngine::load_music`](crate::AudioEngine::load_music).
#[derive(Debug, Default)]
pub struct MusicState {
    loaded: Option<Loaded>,
    playing: Option<Playing>,
    next: Option<Playing>,
    /// Voices of segments that have ended and whose media rings on.
    ringing: Vec<Voice>,
    /// Voices fading out, and the frame each is silent from.
    leaving: Vec<(u64, u64)>,
    request: Option<Request>,
    stingers: Vec<usize>,
    ducks: Vec<Duck>,
    intensity: f32,
    intensity_target: f32,
    /// Seconds the intensity still takes to reach its target.
    intensity_left_s: f32,
    next_key: u64,
    now: u64,
    rate: u32,
}

impl MusicState {
    pub(crate) fn load(&mut self, set: &MusicSet) {
        self.loaded = Some(Loaded::new(set));
    }

    /// Forgets the set and everything that plays. The intensity stays, and so does the count of
    /// keys, so a voice still fading is never taken for a new one.
    pub(crate) fn unload(&mut self) {
        *self = Self {
            intensity: self.intensity,
            intensity_target: self.intensity_target,
            intensity_left_s: self.intensity_left_s,
            next_key: self.next_key,
            now: self.now,
            rate: self.rate,
            // The layers fade out as far down as they were.
            ducks: std::mem::take(&mut self.ducks),
            ..Self::default()
        };
    }

    // ---------------------------------------------------------------- what a game asks

    /// Changes to `state` on the next beat, bar or segment end; from silence it starts at once.
    /// Asking for the state that plays, or is about to, changes nothing, so a game can ask every
    /// frame for a state that loops. Ask once for one that ends by itself ([`MusicEnd::Then`],
    /// [`MusicEnd::Stop`]), or it plays again. A new request replaces one still waiting. False
    /// when the set has no such state.
    pub fn request(&mut self, state: MusicStateId, quantise: Quantise) -> bool {
        self.request_in(state, 0.0, quantise)
    }

    /// Like [`MusicState::request`], for a change the game can see coming: it lands on the beat
    /// or bar line nearest to `seconds` from now, so music can build through a break and arrive
    /// with the next round.
    pub fn request_in(&mut self, state: MusicStateId, seconds: f32, quantise: Quantise) -> bool {
        let known = self
            .loaded
            .as_ref()
            .is_some_and(|l| l.states.contains_key(&state));
        if known {
            self.ask(Some(state), seconds, quantise, None);
        }
        known
    }

    /// Falls silent on the next beat, bar or segment end, fading over `fade_ms` from there.
    pub fn stop(&mut self, quantise: Quantise, fade_ms: u32) {
        self.ask(None, 0.0, quantise, Some(fade_ms.min(MAX_FADE_MS)));
    }

    fn ask(
        &mut self,
        to: Option<MusicStateId>,
        seconds: f32,
        quantise: Quantise,
        fade_out_ms: Option<u32>,
    ) {
        self.request = (self.heading() != to).then_some(Request {
            to,
            quantise,
            delay_s: if seconds.is_finite() {
                seconds.max(0.0)
            } else {
                0.0
            },
            aim: None,
            fade_out_ms,
        });
    }

    /// Plays a stinger over the music on the beat or bar it is authored for, or at once when
    /// there is no music. False when the set has no such stinger or too many already wait.
    pub fn stinger(&mut self, stinger: StingerId) -> bool {
        let index = self
            .loaded
            .as_ref()
            .and_then(|l| l.stingers.get(&stinger).copied());
        match index {
            Some(index) if self.stingers.len() < MAX_WAITING_STINGERS => {
                self.stingers.push(index);
                true
            }
            _ => false,
        }
    }

    /// Sets the intensity, 0 to 1, which fades the layers in and out as each is authored to.
    pub fn set_intensity(&mut self, intensity: f32) {
        self.set_intensity_over(intensity, 0.0);
    }

    /// Moves the intensity to `intensity` over `seconds`, such as a build through a break.
    pub fn set_intensity_over(&mut self, intensity: f32, seconds: f32) {
        if !intensity.is_finite() {
            return;
        }
        self.intensity_target = intensity.clamp(0.0, 1.0);
        self.intensity_left_s = if seconds.is_finite() {
            seconds.max(0.0)
        } else {
            0.0
        };
        if self.intensity_left_s == 0.0 {
            self.intensity = self.intensity_target;
        }
    }

    // ---------------------------------------------------------------- what a game can see

    /// The intensity now.
    pub fn intensity(&self) -> f32 {
        self.intensity
    }

    /// The state that plays, or `None` in silence. A segment between two states belongs to the
    /// one it leads to.
    pub fn state(&self) -> Option<MusicStateId> {
        Some(self.loaded.as_ref()?.state_id(self.playing.as_ref()?.state))
    }

    /// The name of the segment that plays.
    pub fn segment(&self) -> Option<&str> {
        let segment = self.playing.as_ref()?.segment;
        Some(&self.loaded.as_ref()?.set.segments[segment].name)
    }

    /// The state a change waits to enter: `Some(None)` is silence, `None` no change.
    pub fn pending(&self) -> Option<Option<MusicStateId>> {
        let change = self.next.as_ref().filter(|n| n.change);
        match (&self.request, &self.playing) {
            (Some(request), _) => Some(request.to),
            (None, _) if change.is_some() => Some(self.heading()),
            (None, Some(p)) if p.stop_asked => Some(None),
            _ => None,
        }
    }

    /// Where the music is in its bar, for things that move with the beat.
    pub fn position(&self) -> Option<MusicPosition> {
        let (p, grid) = self.playing_grid()?;
        let s = (self.now as f64 - p.start) / f64::from(self.rate.max(1));
        Some(grid.position(s))
    }

    /// Seconds until the music's next beat, bar or segment end, so a game can hold something
    /// back to land on it: act once it is less than a frame, since it then starts again from the
    /// next one. `None` in silence.
    pub fn seconds_to(&self, quantise: Quantise) -> Option<f32> {
        let (p, grid) = self.playing_grid()?;
        let rate = f64::from(self.rate.max(1));
        let s = (self.now as f64 - p.start) / rate;
        let end = (p.end - p.start) / rate;
        let at = match quantise {
            Quantise::Immediate => s,
            Quantise::SegmentEnd => end,
            Quantise::Beat | Quantise::Bar => grid.around(s, quantise == Quantise::Bar).1.min(end),
        };
        Some((at - s).max(0.0) as f32)
    }

    fn playing_grid(&self) -> Option<(&Playing, &Grid)> {
        let playing = self.playing.as_ref()?;
        Some((playing, &self.loaded.as_ref()?.grids[playing.segment]))
    }

    /// The state the music is in once what is already handed over has happened.
    fn heading(&self) -> Option<MusicStateId> {
        let last = self.next.as_ref().or(self.playing.as_ref())?;
        if last.stop_asked {
            return None;
        }
        Some(self.loaded.as_ref()?.state_id(last.state))
    }

    // ---------------------------------------------------------------- the plan

    /// Moves the music to `now` and says what to do for it. Returns how far the layers are
    /// ducked, in dB.
    pub(crate) fn advance(
        &mut self,
        now: u64,
        elapsed: u64,
        rate: u32,
        margin: u64,
        seconds: MediaSeconds<'_>,
        out: &mut Vec<Action>,
    ) -> f32 {
        self.now = now;
        self.rate = rate;
        let hz = f64::from(rate.max(1));
        let step_s = (elapsed as f64 / hz) as f32;
        // Within rounding of the end is the end.
        if step_s + 1e-4 >= self.intensity_left_s {
            self.intensity = self.intensity_target;
            self.intensity_left_s = 0.0;
        } else {
            self.intensity +=
                (self.intensity_target - self.intensity) * step_s / self.intensity_left_s;
            self.intensity_left_s -= step_s;
        }
        self.ducks.retain(|d| d.ends > now);
        let duck_db = |ducks: &[Duck]| {
            let ducks = ducks.iter().map(|d| d.level.value(now));
            ducks.fold(0.0, f32::max)
        };
        let Some(loaded) = self.loaded.take() else {
            return duck_db(&self.ducks);
        };
        // A game that updates rarely plans further ahead, so no line falls between two updates.
        let stride = 2.0 * elapsed as f64;
        let clock = Clock {
            now,
            rate: hz,
            soonest: (now + margin) as f64,
            commit: (COMMIT_S * hz).max(stride) + margin as f64,
            look_ahead: (LOOK_AHEAD_S * hz).max(stride) + margin as f64,
        };
        self.move_on(&loaded, &clock, seconds, out);
        self.change(&loaded, &clock, seconds, out);
        self.follow(&loaded, &clock, seconds, out);
        self.move_on(&loaded, &clock, seconds, out);
        self.start_stingers(&loaded, &clock, seconds, out);
        self.move_layers(&loaded, &clock, out);
        self.leaving.retain(|&(key, silent)| {
            if silent <= now {
                out.push(Action::Stop { key });
            }
            silent > now
        });
        self.ringing.retain(|v| v.ends > now as f64);
        self.loaded = Some(loaded);
        duck_db(&self.ducks)
    }

    /// Makes the next segment the one that plays once its time has come, catching up with a
    /// clock that moved past whole segments.
    fn move_on(
        &mut self,
        loaded: &Loaded,
        clock: &Clock,
        seconds: MediaSeconds<'_>,
        out: &mut Vec<Action>,
    ) {
        let now = clock.now as f64;
        loop {
            if self.next.as_ref().is_some_and(|n| n.start <= now) {
                if let Some(old) = self.playing.take() {
                    self.ringing.extend(old.voices);
                }
                self.playing = self.next.take();
            }
            let Some(playing) = &self.playing else { return };
            if playing.stops.is_some_and(|at| at <= now) {
                if let Some(old) = self.playing.take() {
                    self.ringing.extend(old.voices);
                }
                return;
            }
            if playing.end > now || playing.stops.is_some() || self.next.is_some() {
                return;
            }
            self.plan_next(loaded, clock, seconds, out);
        }
    }

    /// Hands over the segment after the one that plays when its start is near.
    fn follow(
        &mut self,
        loaded: &Loaded,
        clock: &Clock,
        seconds: MediaSeconds<'_>,
        out: &mut Vec<Action>,
    ) {
        if self.next.is_none()
            && let Some(playing) = &self.playing
            && playing.stops.is_none()
            && playing.end - clock.now as f64 <= clock.look_ahead
        {
            self.plan_next(loaded, clock, seconds, out);
        }
    }

    fn plan_next(
        &mut self,
        loaded: &Loaded,
        clock: &Clock,
        seconds: MediaSeconds<'_>,
        out: &mut Vec<Action>,
    ) {
        let Some(playing) = &mut self.playing else {
            return;
        };
        match loaded.after(playing.state, playing.step) {
            Some((state, step)) => {
                let fade_in = if state == playing.state {
                    0
                } else {
                    loaded.transition(Some(playing.state), Some(state)).2
                };
                let start = playing.end;
                self.next =
                    Some(self.enter(loaded, clock, seconds, out, (state, step), start, fade_in));
            }
            None => playing.stops = Some(playing.end),
        }
    }

    /// Plans a segment and starts its voices.
    #[allow(clippy::too_many_arguments)]
    fn enter(
        &mut self,
        loaded: &Loaded,
        clock: &Clock,
        seconds: MediaSeconds<'_>,
        out: &mut Vec<Action>,
        (state, step): (usize, Step),
        start: f64,
        fade_in_ms: u32,
    ) -> Playing {
        let segment = loaded.segment_of(state, step);
        let def = &loaded.set.segments[segment];
        let longest = def
            .layers
            .iter()
            .filter_map(|l| seconds(&l.media))
            .fold(0.0, f64::max);
        let length = if def.bars > 0 {
            loaded.grids[segment].bar_at(def.bars)
        } else {
            longest
        };
        let end = start + length.max(MIN_SEGMENT_S) * clock.rate;
        let start_frame = start.round() as u64;
        // The same segment again carries on with its layers where they were.
        let before = self.playing.as_ref().filter(|p| p.segment == segment);
        let mut voices = Vec::new();
        for (layer, l) in def.layers.iter().enumerate() {
            let Some(media_s) = seconds(&l.media) else {
                continue;
            };
            let same = before.and_then(|p| p.voices.iter().find(|v| v.layer == layer));
            let (level, target) = match same {
                Some(v) if fade_in_ms == 0 => (v.level, v.target),
                _ => {
                    let target = loaded.target(segment, layer, self.intensity);
                    let fade = clock.frames(fade_in_ms);
                    (Level::enter(start_frame, fade, target), target)
                }
            };
            let voice = Voice {
                key: self.next_key,
                layer,
                level,
                target,
                ends: start + media_s * clock.rate,
            };
            self.next_key += 1;
            // Nothing to hear from a segment the clock has already passed.
            if voice.ends > clock.now as f64 && end > clock.now as f64 {
                out.push(Action::Start {
                    key: voice.key,
                    media: l.media.clone(),
                    volume: db_to_gain(l.volume_db),
                    start_frame,
                    level,
                    over: false,
                });
                voices.push(voice);
            }
        }
        Playing {
            state,
            step,
            segment,
            start,
            end,
            voices,
            change: false,
            stops: None,
            stop_asked: false,
        }
    }

    /// Carries out the waiting request when its line is near.
    fn change(
        &mut self,
        loaded: &Loaded,
        clock: &Clock,
        seconds: MediaSeconds<'_>,
        out: &mut Vec<Action>,
    ) {
        let Some(mut request) = self.request else {
            return;
        };
        if request.delay_s > 0.0 {
            let frames = f64::from(request.delay_s) * clock.rate;
            request.aim = Some(clock.now.saturating_add(frames as u64));
            request.delay_s = 0.0;
            self.request = Some(request);
        }
        // A change already handed over happens first.
        let committed = self.next.as_ref().is_some_and(|n| n.change)
            || self.playing.as_ref().is_some_and(|p| p.stop_asked);
        if committed {
            return;
        }
        let at = match &self.playing {
            Some(p) => p.line(
                &loaded.grids[p.segment],
                clock,
                request.quantise,
                request.aim,
            ),
            None => Some(
                request
                    .aim
                    .map_or(clock.soonest, |a| (a as f64).max(clock.soonest)),
            ),
        };
        let Some(at) = at.filter(|at| at - clock.now as f64 <= clock.commit) else {
            return;
        };
        self.request = None;
        // The segment that would have followed gives way.
        if let Some(next) = self.next.take() {
            let keys = next.voices.iter().map(|v| Action::Stop { key: v.key });
            out.extend(keys);
        }
        let from = self.playing.as_ref().map(|p| p.state);
        let to = request.to.and_then(|id| loaded.states.get(&id).copied());
        let (_, fade_out, fade_in) = loaded.transition(from, to);
        let fade_out = clock.frames(request.fade_out_ms.unwrap_or(fade_out));
        // Whatever sounds fades from the line on, tails of earlier segments too.
        let playing = self.playing.as_mut().map(|p| std::mem::take(&mut p.voices));
        let old = playing.into_iter().flatten().chain(self.ringing.drain(..));
        for mut v in old {
            let line = at.round() as u64;
            v.level.fade(clock.now, line, 0.0, fade_out);
            out.push(Action::Level {
                key: v.key,
                level: v.level,
            });
            self.leaving.push((v.key, line + u64::from(fade_out)));
        }
        match to {
            Some(to) => {
                if let Some(p) = &mut self.playing {
                    p.stops = None;
                }
                let step = loaded.first(from, to);
                let mut next = self.enter(loaded, clock, seconds, out, (to, step), at, fade_in);
                next.change = true;
                self.next = Some(next);
            }
            None => {
                if let Some(p) = &mut self.playing {
                    p.stops = Some(at);
                    p.stop_asked = true;
                }
            }
        }
    }

    fn start_stingers(
        &mut self,
        loaded: &Loaded,
        clock: &Clock,
        seconds: MediaSeconds<'_>,
        out: &mut Vec<Action>,
    ) {
        let waiting = std::mem::take(&mut self.stingers);
        for index in waiting {
            let def = &loaded.set.stingers[index];
            let line = |p: &Playing| p.line(&loaded.grids[p.segment], clock, def.quantise, None);
            // Once a new segment has taken over, its start is a line of its own.
            let handover = self
                .next
                .as_ref()
                .map(|n| n.start)
                .filter(|&start| start >= clock.soonest);
            let at = match (self.playing.as_ref().map(line), handover) {
                (Some(Some(at)), Some(start)) => Some(at.min(start)),
                (Some(at), start) => at.or(start),
                (None, _) => Some(clock.soonest),
            };
            let Some(at) = at.filter(|at| at - clock.now as f64 <= clock.commit) else {
                self.stingers.push(index);
                continue;
            };
            let Some(length) = seconds(&def.media) else {
                continue;
            };
            let start = at.round() as u64;
            let ends = start + (length * clock.rate) as u64;
            out.push(Action::Start {
                key: self.next_key,
                media: def.media.clone(),
                volume: db_to_gain(def.volume_db),
                start_frame: start,
                level: Level::enter(start, 0, 1.0),
                over: true,
            });
            self.next_key += 1;
            if def.duck_db > 0.0 {
                let attack = clock.frames(def.duck_attack_ms);
                let release = clock.frames(def.duck_release_ms);
                let mut level = Level::enter(start, attack, def.duck_db);
                let back = ends
                    .saturating_sub(u64::from(release))
                    .max(start + (ends - start) / 2)
                    .max(start + u64::from(attack) + 1);
                level.fade(start, back, 0.0, release);
                self.ducks.push(Duck {
                    level,
                    ends: ends.max(back + u64::from(release)),
                });
            }
        }
    }

    /// Fades each layer to the level the intensity gives it now.
    fn move_layers(&mut self, loaded: &Loaded, clock: &Clock, out: &mut Vec<Action>) {
        let intensity = self.intensity;
        let current = self.playing.as_ref().map(|p| (p.segment, p.start));
        // The line layers wait for is the playing segment's, for the one that follows it too.
        let line = self.playing.as_ref().and_then(|p| {
            let quantise = loaded.set.segments[p.segment].layer_changes;
            p.line(&loaded.grids[p.segment], clock, quantise, None)
        });
        for p in [&mut self.playing, &mut self.next].into_iter().flatten() {
            let entering = p.start > clock.now as f64;
            let follows = !p.change && current.is_some_and(|(segment, _)| segment == p.segment);
            for v in &mut p.voices {
                let target = loaded.target(p.segment, v.layer, intensity);
                let settled = target == 0.0 || target == 1.0;
                let moved = (target - v.target).abs();
                if moved < LEVEL_STEP && !(settled && moved > 0.0) {
                    continue;
                }
                if entering && !follows {
                    // Not heard yet: it comes in at the new level.
                    if p.start < clock.soonest {
                        continue;
                    }
                    let fade = v.level.next.frames;
                    v.level = Level::enter(p.start.round() as u64, fade, target);
                } else {
                    let Some(at) = line.filter(|at| at - clock.now as f64 <= clock.commit) else {
                        continue;
                    };
                    let layer = &loaded.set.segments[p.segment].layers[v.layer];
                    let ms = if target > v.target {
                        layer.fade_in_ms
                    } else {
                        layer.fade_out_ms
                    };
                    // A fade still to begin takes the new level when it does: put off each time,
                    // it would never begin while the intensity keeps moving.
                    let mut at = at.round() as u64;
                    if v.level.next.at > clock.now {
                        at = at.min(v.level.next.at);
                    }
                    v.level.fade(clock.now, at, target, clock.frames(ms));
                }
                v.target = target;
                out.push(Action::Level {
                    key: v.key,
                    level: v.level,
                });
            }
        }
    }
}

#[cfg(test)]
#[path = "music_tests.rs"]
mod tests;
