//! Automatic quality (SET-21): when frames run slow the engine takes quality away one step at a
//! time, and gives it back slowly once they recover.
//!
//! The steps are a [`QualityLadder`]: an ordered list, first step first, that a game fills in or
//! takes from [`QualityLadder::standard`]. A step lowers settings ([`StepChange`]), or carries
//! only a name for the game to act on (a smaller crowd, fewer enemies on screen), or both.
//!
//! [`AutoQuality`] decides from frame intervals, which every platform has, where dynamic
//! resolution (POST-05) needs GPU timestamps that phone browsers often lack. Where both run,
//! resolution answers within frames and the steps over seconds, so a step is taken only for what
//! resolution could not fix. It reads no clock: the same intervals always give the same steps.
//!
//! - **Down:** two seconds in a row with a quarter of their frames late and too long on average
//!   (a 90 Hz phone held to 60 shows long and short frames in turn, which is not slow). Once a
//!   step is taken, one second past 1.4 times the target is enough for the next (SET-22).
//! - **Up:** ten good seconds in a row, one step. A step up that has to be taken back doubles
//!   that wait, to two minutes at most, so quality does not swing.
//! - **Hitches** (one long frame, a hidden page) are not counted.
//! - **When no step helps** (a browser held to 30 frames a second in a power-saving mode, or a
//!   game bound by its CPU) the quality is given back one step at a time, and it tries again
//!   minutes later. At the first step whose loss makes frames slower still, that step is taken
//!   again and the rest are kept: the steps did help and the scene had grown heavier.
//! - **A graphics chip that slows itself down** (heat, or a laptop's power limit) looks the same
//!   from the intervals alone. Where the GPU times the frame and one pass whose work never
//!   changes ([`GpuPace`]), that pass is a clock: when it takes much longer than it did at its
//!   best, the steps are kept (SET-24).
//! - **Session locks** hold: a step takes a locked setting no lower than its lock allows.

use euc_reflect::settings::{Catalogue, Kind, Setting, SettingValue};

use crate::{FrameCap, PlayerValues};

/// `settings.auto_quality`: automatic quality on or off.
pub const AUTO_QUALITY_KEY: &str = "settings.auto_quality";
/// `settings.auto_quality_fps`: the frames a second it holds.
pub const AUTO_QUALITY_FPS_KEY: &str = "settings.auto_quality_fps";

/// Seconds of frames judged together.
const WINDOW_S: f32 = 1.0;
/// Frames a window needs at least, so a very slow game is judged on more than a few.
const WINDOW_FRAMES: u32 = 8;
/// A frame is late past this many times its target: one missed refresh is twice, and a timer's
/// jitter is a few percent.
const LATE: f32 = 1.25;
/// A slow window's mean is also past this many times its target.
const SLOW_MEAN: f32 = 1.05;
/// The share of late frames that makes a window slow, and the most a good one has.
const SLOW_SHARE: f32 = 0.25;
const GOOD_SHARE: f32 = 0.05;
/// Slow windows in a row before a step down.
const SLOW_WINDOWS: u32 = 2;
/// Once a step is taken, one window past this many times the target is enough for the next: a
/// game that far behind would otherwise spend most of a minute on its way down. At the targets of
/// 45 and 60 it lies between two whole refreshes of a 60, 90 or 120 Hz screen, so jitter does not
/// decide it.
const VERY_SLOW_MEAN: f32 = 1.4;
/// Good windows before a step up: at first, and at most after steps up that did not hold.
const GOOD_WINDOWS: u32 = 10;
const MAX_GOOD_WINDOWS: u32 = 120;
/// Windows a step up must last to count as held.
const HELD_WINDOWS: u32 = 60;
/// A lone interval past this is a hitch, not the game's speed.
const HITCH_S: f32 = 0.25;
/// The bottom step must bring the interval under this share of what it was, or the steps did
/// not help.
const HELPED: f32 = 0.9;
/// Windows judged after giving a step back, to tell whether the steps had helped.
const TRIAL_WINDOWS: u32 = 2;
/// Windows before trying again after the steps did not help: at first, and at most.
const REST_WINDOWS: u32 = 300;
const MAX_REST_WINDOWS: u32 = 1200;
/// The chip has slowed itself down once its fixed pass takes this many times its best.
const CHIP_SLOWED: f32 = 1.3;
/// The GPU sets the pace when its frame fills this share of the interval. Below it the chip may
/// have lowered its speed because it has little to do.
const GPU_BUSY: f32 = 0.7;
/// Kinds of fixed work whose best time is remembered.
const WORKS_KEPT: usize = 8;

/// What a step does to one setting. Changes stack: a step works on what the steps before it
/// left. A result outside the setting's range is pulled into it.
#[derive(Clone, Debug, PartialEq)]
pub enum StepChange {
    /// This value, whatever it was. Use it for a toggle's off or a choice's cheapest option: on
    /// a preset already below the value it would raise quality.
    Set(SettingValue),
    /// The number, or this where it is larger.
    AtMost(f64),
    /// The number times this.
    Times(f64),
}

/// One step of a [`QualityLadder`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QualityStep {
    /// What the game asks for by ([`AutoQuality::is_on`]) and reports print.
    pub name: String,
    /// Setting keys and what happens to them.
    pub changes: Vec<(String, StepChange)>,
}

impl QualityStep {
    /// A step with no setting changes, for the game to act on by its name.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            changes: Vec::new(),
        }
    }

    fn with(mut self, key: &str, change: StepChange) -> Self {
        self.changes.push((key.into(), change));
        self
    }

    /// Also sets `key` to `value` ([`StepChange::Set`]).
    pub fn set(self, key: &str, value: SettingValue) -> Self {
        self.with(key, StepChange::Set(value))
    }

    /// Also turns the toggle `key` off.
    pub fn off(self, key: &str) -> Self {
        self.set(key, SettingValue::Bool(false))
    }

    /// Also holds `key` to `most` ([`StepChange::AtMost`]).
    pub fn at_most(self, key: &str, most: f64) -> Self {
        self.with(key, StepChange::AtMost(most))
    }

    /// Also multiplies `key` by `by` ([`StepChange::Times`]).
    pub fn times(self, key: &str, by: f64) -> Self {
        self.with(key, StepChange::Times(by))
    }

    /// Also multiplies the render scale by `by`: the fixed one, and dynamic resolution's lowest
    /// and highest. The fixed one alone changes nothing while dynamic resolution is on (SET-26).
    pub fn resolution(self, by: f64) -> Self {
        self.times("r.post.scale", by)
            .times("r.post.drs_min_scale", by)
            .times("r.post.drs_max_scale", by)
    }
}

/// The ordered steps automatic quality takes, the first one first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QualityLadder {
    pub steps: Vec<QualityStep>,
}

impl QualityLadder {
    pub fn new(steps: impl IntoIterator<Item = QualityStep>) -> Self {
        Self {
            steps: steps.into_iter().collect(),
        }
    }

    /// The engine's own steps, for any 3D game: what is missed least goes first. After
    /// the first three, a view with no light probes, captures, lightmaps or area lights is lit by
    /// the lighting's short program (LGT-61, SET-25). A game puts its own steps before, between or
    /// after them. Steps that change nothing at the preset in force are passed over, so one list
    /// serves every preset.
    pub fn standard() -> Self {
        let text = |v: &str| SettingValue::Text(v.into());
        Self::new([
            QualityStep::new("fine effects")
                .off("r.shadow.contact")
                .off("r.post.dof")
                .off("r.post.mblur")
                .set("r.gi.reflections", text("probes")),
            QualityStep::new("ambient occlusion").set("r.gi.ao", text("off")),
            QualityStep::new("bounced light").set("r.gi.method", text("baked")),
            QualityStep::new("shadow detail")
                .at_most("r.shadow.pcf_samples", 4.0)
                .at_most("r.shadow.cascades", 2.0)
                .at_most("r.shadow.resolution", 1024.0),
            QualityStep::new("shadow distance")
                .times("r.shadow.distance_m", 0.6)
                .at_most("r.shadow.max_local_lights", 1.0),
            QualityStep::new("resolution").resolution(0.85),
            QualityStep::new("scenery distance")
                .times("foliage.groundcover_distance_m", 0.6)
                .times("foliage.impostor_distance_m", 0.7)
                .times("geo.error_threshold_px", 1.5),
            QualityStep::new("sky and glow")
                .set("r.env.cloud_mode", text("flat"))
                .off("r.post.bloom"),
            QualityStep::new("lamp shadows")
                .at_most("r.shadow.max_local_lights", 0.0)
                .times("r.shadow.distance_m", 0.6),
            QualityStep::new("lowest resolution").resolution(0.8),
        ])
    }

    /// What is wrong with the steps against `catalogue`: an empty or repeated name, a setting
    /// that does not exist, is not read yet or needs a restart, and a change its kind refuses.
    pub fn problems(&self, catalogue: &Catalogue) -> Vec<String> {
        let mut problems = Vec::new();
        for (i, step) in self.steps.iter().enumerate() {
            let name = &step.name;
            if name.trim().is_empty() {
                problems.push(format!("step {} has no name", i + 1));
            } else if self.steps[..i].iter().any(|s| s.name == *name) {
                problems.push(format!("{name}: two steps have this name"));
            }
            for (key, change) in &step.changes {
                let mut bad = |why: String| problems.push(format!("{name}: {key} {why}"));
                let Some(setting) = catalogue.setting(key) else {
                    bad("is not a setting".into());
                    continue;
                };
                if key == crate::QUALITY_PRESET_KEY || key.starts_with(AUTO_QUALITY_KEY) {
                    bad("is what automatic quality works from".into());
                } else if !setting.live {
                    bad("is not read by the engine yet".into());
                } else if setting.restart {
                    bad("needs a restart to change".into());
                }
                match change {
                    StepChange::Set(value) => {
                        if let Err(why) = setting.kind.accept(value) {
                            bad(format!("cannot be set: {why}"));
                        }
                    }
                    StepChange::AtMost(n) | StepChange::Times(n) => {
                        if setting.default.as_f64().is_none() {
                            bad("is not a number".into());
                        } else if !n.is_finite() || *n < 0.0 {
                            bad(format!("cannot change by {n}"));
                        }
                    }
                }
            }
        }
        problems
    }
}

/// One frame, as [`AutoQuality::frame`] judges it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameTime {
    /// Seconds since the frame before it began.
    pub interval_s: f32,
    /// Seconds a frame should take ([`AutoQuality::target_s`]).
    pub target_s: f32,
    /// Dynamic resolution is at its lowest scale, so there is no room to step up into.
    pub resolution_at_floor: bool,
}

/// How long the GPU took, as [`AutoQuality::gpu`] takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuPace {
    /// Milliseconds of the whole frame.
    pub frame_ms: f32,
    /// Milliseconds a megapixel of a pass whose work never changes with the quality, such as
    /// post's last step (`PostHandle::gpu_pace` in `euc_post`).
    pub fixed_ms: f32,
    /// Which work that was: any number that differs when the pass does other work, such as after
    /// sharpening was turned on. Times are only compared where it is the same.
    pub work: u64,
}

/// What automatic quality found out, for the log ([`AutoQuality::take_note`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum QualityNote {
    /// The steps are all taken and frames are still slow, but the graphics chip runs this many
    /// times slower than at its best, so the steps are kept.
    ChipSlowed(f32),
    /// The steps did not make frames faster, so they are being given back one at a time.
    NoHelp,
    /// Giving a step back made frames slower, so the steps are kept after all.
    Helped,
}

/// The state of automatic quality for one client.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoQuality {
    ladder: QualityLadder,
    /// Whether each step changes anything at the preset in force ([`AutoQuality::refresh`]).
    counts: Vec<bool>,
    /// Steps taken: the first `level` of the ladder.
    level: usize,
    window: Window,
    /// Skip the next window: a step's own cost (a pipeline built, an array made again).
    settling: bool,
    slow_run: u32,
    good_run: u32,
    /// Good windows the next step up waits for.
    wait: u32,
    /// Windows since the last step up, while it has not yet held.
    risen: Option<u32>,
    /// The mean interval when the first step was taken, and the fixed pass's time then.
    before: Option<(f32, Option<Fixed>)>,
    /// Windows left before trying again, and the next rest's length.
    resting: u32,
    rest: u32,
    /// A step was just given back, to see whether the steps had helped.
    trial: Option<Trial>,
    pace: Pace,
    note: Option<QualityNote>,
    /// Windows left in which the bottom step is kept, because giving the quality back made
    /// frames slower.
    keep: u32,
    last_was_long: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Trial {
    /// The level before the last step given back, and the mean interval with every step taken.
    level: usize,
    mean: f32,
    windows: u32,
    /// Of the windows since.
    frames: u32,
    seconds: f32,
}

/// The fixed pass's time, and which work it did.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fixed {
    ms: f32,
    work: u64,
}

/// The GPU's times over the window being gathered, and the fixed pass's since the start.
#[derive(Clone, Debug, Default, PartialEq)]
struct Pace {
    count: u32,
    frame_ms: f32,
    fixed_ms: f32,
    work: u64,
    /// The fixed pass's mean over the last window that had one, and the share of the interval the
    /// GPU's frame filled.
    fixed: Option<Fixed>,
    busy: f32,
    /// For each kind of work, the least two windows in a row stayed under, the newest kind last.
    best: Vec<Fixed>,
}

impl Pace {
    /// Starts the window again: the fixed pass does other work from here on.
    fn other_work(&mut self, work: u64) {
        (self.count, self.frame_ms, self.fixed_ms) = (0, 0.0, 0.0);
        self.fixed = None;
        self.work = work;
    }

    /// Ends the window, whose mean interval is `mean` seconds.
    fn end(&mut self, mean: f32) {
        let n = std::mem::take(&mut self.count) as f32;
        let frame_ms = std::mem::take(&mut self.frame_ms) / n;
        let ms = std::mem::take(&mut self.fixed_ms) / n;
        if n == 0.0 {
            (self.fixed, self.busy) = (None, 0.0);
            return;
        }
        let work = self.work;
        if let Some(last) = self.fixed {
            let held = last.ms.max(ms);
            if let Some(best) = self.best.iter_mut().find(|b| b.work == work) {
                best.ms = best.ms.min(held);
            } else {
                if self.best.len() == WORKS_KEPT {
                    self.best.remove(0);
                }
                self.best.push(Fixed { ms: held, work });
            }
        }
        (self.fixed, self.busy) = (Some(Fixed { ms, work }), frame_ms / 1000.0 / mean);
    }

    /// How many times slower than at its best the chip runs, when that is what holds the game up.
    fn slowed(&self) -> Option<f32> {
        let now = self.fixed?;
        let best = self.best.iter().find(|b| b.work == now.work)?;
        let times = now.ms / best.ms;
        (self.busy >= GPU_BUSY && times >= CHIP_SLOWED).then_some(times)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Window {
    frames: u32,
    late: u32,
    seconds: f32,
}

impl Default for AutoQuality {
    fn default() -> Self {
        Self::new(QualityLadder::standard())
    }
}

impl AutoQuality {
    pub fn new(ladder: QualityLadder) -> Self {
        Self {
            counts: vec![true; ladder.steps.len()],
            ladder,
            level: 0,
            window: Window::default(),
            settling: true,
            slow_run: 0,
            good_run: 0,
            wait: GOOD_WINDOWS,
            risen: None,
            before: None,
            resting: 0,
            rest: REST_WINDOWS,
            trial: None,
            pace: Pace::default(),
            note: None,
            keep: 0,
            last_was_long: false,
        }
    }

    pub fn ladder(&self) -> &QualityLadder {
        &self.ladder
    }

    /// How many of the ladder's steps are taken. 0 is the preset as it is.
    pub fn level(&self) -> usize {
        self.level
    }

    /// The steps taken, the first one first.
    pub fn taken(&self) -> &[QualityStep] {
        &self.ladder.steps[..self.level]
    }

    /// Whether the step called `name` is taken.
    pub fn is_on(&self, name: &str) -> bool {
        self.taken().iter().any(|step| step.name == name)
    }

    /// Whether it has given up for now, because the steps did not make frames faster.
    pub fn resting(&self) -> bool {
        self.resting > 0 || self.trial.is_some()
    }

    /// Gives every step back and starts again: the preset changed, or it was turned off.
    pub fn reset(&mut self) {
        *self = Self {
            counts: std::mem::take(&mut self.counts),
            pace: std::mem::take(&mut self.pace),
            ..Self::new(std::mem::take(&mut self.ladder))
        };
    }

    /// Keeps the steps and judges them afresh: the player changed a setting other than the preset,
    /// so what was found out about the steps may no longer hold.
    pub fn settings_changed(&mut self) {
        self.interrupted();
        (self.slow_run, self.good_run, self.wait) = (0, 0, GOOD_WINDOWS);
        (self.trial, self.risen) = (None, None);
        (self.resting, self.keep) = (0, 0);
    }

    /// Drops the frames gathered so far, after a pause in which none were drawn.
    pub fn interrupted(&mut self) {
        self.window = Window::default();
        (self.pace.count, self.pace.frame_ms, self.pace.fixed_ms) = (0, 0.0, 0.0);
        self.last_was_long = false;
        self.settling = true;
    }

    /// Counts a finished frame's GPU times, on a device that gives them. Without any, a chip that
    /// slows itself down cannot be told from steps that do not help.
    pub fn gpu(&mut self, pace: GpuPace) {
        if pace.frame_ms > 0.0 && pace.fixed_ms > 0.0 && (pace.frame_ms + pace.fixed_ms).is_finite()
        {
            if self.pace.work != pace.work {
                self.pace.other_work(pace.work);
            }
            self.pace.count += 1;
            self.pace.frame_ms += pace.frame_ms;
            self.pace.fixed_ms += pace.fixed_ms;
        }
    }

    /// How many times slower than at its best the graphics chip runs, while it has slowed itself
    /// down and holds the game up.
    pub fn chip_slowed(&self) -> Option<f32> {
        self.pace.slowed()
    }

    /// What it found out since the last call, for the log.
    pub fn take_note(&mut self) -> Option<QualityNote> {
        self.note.take()
    }

    /// Whether the settings turn automatic quality on.
    pub fn wanted(values: &PlayerValues) -> bool {
        let on = values.in_force(AUTO_QUALITY_KEY);
        on.and_then(|v| v.as_bool()).unwrap_or(false)
    }

    /// The seconds a frame should take: `settings.auto_quality_fps`, or the player's frame cap
    /// or the display where that is slower.
    pub fn target_s(values: &PlayerValues, display_hz: Option<f64>) -> f32 {
        let fps = values.in_force(AUTO_QUALITY_FPS_KEY);
        let fps = fps.and_then(|v| v.as_f64()).unwrap_or(60.0);
        let cap = FrameCap::from_lookup(&|k| values.get(k)).cap_hz(display_hz);
        [cap, display_hz]
            .into_iter()
            .flatten()
            .filter(|hz| *hz > 1.0)
            .fold(fps, f64::min)
            .recip() as f32
    }

    /// The value of `key` under the steps taken: [`PlayerValues::get`] with the changes on top.
    /// A row the game does not show that a step gave a value keeps one once the step is given
    /// back: the preset's, so what the step lowered comes back.
    pub fn value(&self, values: &PlayerValues, key: &str) -> Option<SettingValue> {
        let value = self.value_at(values, key, self.level);
        if value.is_some() {
            values.give(key);
        }
        value
    }

    fn value_at(&self, values: &PlayerValues, key: &str, level: usize) -> Option<SettingValue> {
        let mut value = values.get(key);
        for step in &self.ladder.steps[..level] {
            for (_, change) in step.changes.iter().filter(|(k, _)| k == key) {
                // A row the game does not show reads as unset; its value is the preset's.
                let from = value.take().or_else(|| values.in_force(key));
                value = from.map(|from| {
                    let to = changed(values.setting(key), from.clone(), change);
                    values.locks().enforce(key, &to, &from)
                });
            }
        }
        value
    }

    /// Finds the steps that change something under `values`. Call it when they change.
    pub fn refresh(&mut self, values: &PlayerValues) {
        self.refresh_with(values, &|_, value| value);
    }

    /// [`Self::refresh`], where `effective` says what the engine makes of a setting's value. A step
    /// whose values all come to the same is passed over, such as one that lowers the render scale
    /// below what the upscaler takes.
    pub fn refresh_with(
        &mut self,
        values: &PlayerValues,
        effective: &dyn Fn(&str, SettingValue) -> SettingValue,
    ) {
        self.counts = (0..self.ladder.steps.len())
            .map(|i| {
                let changes = &self.ladder.steps[i].changes;
                let shown = |key: &str, level| {
                    let value = self.value_at(values, key, level);
                    let value = value.or_else(|| values.in_force(key))?;
                    Some(effective(key, value))
                };
                changes.is_empty()
                    || changes
                        .iter()
                        .any(|(key, _)| shown(key, i) != shown(key, i + 1))
            })
            .collect();
    }

    /// Counts one frame. Returns the level when it changed; the client then applies its
    /// settings again.
    pub fn frame(&mut self, frame: FrameTime) -> Option<usize> {
        let FrameTime {
            interval_s,
            target_s,
            ..
        } = frame;
        if !(interval_s.is_finite() && interval_s > 0.0 && target_s > 0.0) {
            return None;
        }
        let long = interval_s > HITCH_S.max(target_s * 4.0);
        if long && !std::mem::replace(&mut self.last_was_long, long) {
            return None;
        }
        self.last_was_long = long;
        self.window.frames += 1;
        self.window.seconds += interval_s;
        if interval_s > target_s * LATE {
            self.window.late += 1;
        }
        if self.window.seconds < WINDOW_S || self.window.frames < WINDOW_FRAMES {
            return None;
        }
        let window = std::mem::take(&mut self.window);
        self.pace.end(window.seconds / window.frames as f32);
        if std::mem::take(&mut self.settling) {
            return None;
        }
        let was = self.level;
        self.judge(window, target_s, frame.resolution_at_floor);
        if self.level == was {
            return None;
        }
        (self.slow_run, self.good_run, self.settling) = (0, 0, true);
        Some(self.level)
    }

    fn judge(&mut self, window: Window, target_s: f32, resolution_at_floor: bool) {
        if self.trial.is_some() {
            self.judge_trial(window);
            return;
        }
        self.keep = self.keep.saturating_sub(1);
        if self.resting > 0 {
            self.resting -= 1;
            return;
        }
        if let Some(windows) = &mut self.risen {
            *windows += 1;
            if *windows >= HELD_WINDOWS {
                (self.risen, self.wait) = (None, GOOD_WINDOWS);
            }
        }
        let late = window.late as f32 / window.frames as f32;
        let mean = window.seconds / window.frames as f32;
        if late >= SLOW_SHARE && mean > target_s * SLOW_MEAN {
            self.good_run = 0;
            self.slow_run += 1;
            // Giving every step back, once none is left, still waits for the second window.
            let falling =
                self.level > 0 && self.risen.is_none() && self.counts[self.level..].contains(&true);
            if self.slow_run >= SLOW_WINDOWS || falling && mean > target_s * VERY_SLOW_MEAN {
                self.step_down(mean);
            }
        } else if late <= GOOD_SHARE && !resolution_at_floor {
            self.slow_run = 0;
            self.good_run += 1;
            if self.good_run >= self.wait && self.level > 0 {
                self.level = self.one_up();
                self.risen = Some(0);
                if self.level == 0 {
                    self.before = None;
                }
            }
        } else {
            (self.slow_run, self.good_run) = (0, 0);
        }
    }

    /// The level with one step fewer. Steps under it that change nothing go with it.
    fn one_up(&self) -> usize {
        let counts = |i: &usize| self.counts[*i];
        let last = (0..self.level).rev().find(counts).unwrap_or(0);
        (0..last).rev().find(counts).map_or(0, |i| i + 1)
    }

    fn step_down(&mut self, mean: f32) {
        if self.risen.take().is_some() {
            self.wait = (self.wait * 2).min(MAX_GOOD_WINDOWS);
        }
        let fixed = self.pace.fixed;
        let (before, fixed_before) = *self.before.get_or_insert((mean, fixed));
        let steps = self.ladder.steps.len();
        if let Some(next) = (self.level..steps).find(|i| self.counts[*i]) {
            self.level = next + 1;
        } else if self.level > 0 && self.keep == 0 {
            if let Some(times) = self.pace.slowed() {
                self.note = Some(QualityNote::ChipSlowed(times));
                self.keep = REST_WINDOWS;
                return;
            }
            // Against what the first step's frames would take at the chip's speed now.
            let slower = match (fixed, fixed_before) {
                (Some(now), Some(then)) if self.pace.busy >= GPU_BUSY && now.work == then.work => {
                    (now.ms / then.ms).max(1.0)
                }
                _ => 1.0,
            };
            if mean <= before * slower * HELPED {
                return;
            }
            self.note = Some(QualityNote::NoHelp);
            self.trial = Some(Trial {
                level: self.level,
                mean,
                windows: 0,
                frames: 0,
                seconds: 0.0,
            });
            self.level = self.one_up();
        }
    }

    /// Judges the step given back: slower than with every step, and they had helped after all (the
    /// scene grew heavier since the first), so it is taken again and the rest are kept; otherwise
    /// the next is given back, and with none left it rests.
    fn judge_trial(&mut self, window: Window) {
        let Some(mut trial) = self.trial.take() else {
            return;
        };
        trial.windows += 1;
        trial.frames += window.frames;
        trial.seconds += window.seconds;
        if trial.windows < TRIAL_WINDOWS {
            self.trial = Some(trial);
            return;
        }
        let mean = trial.seconds / trial.frames as f32;
        if mean > trial.mean / HELPED {
            self.level = trial.level;
            self.before = Some((mean, self.pace.fixed));
            self.keep = REST_WINDOWS;
            self.note = Some(QualityNote::Helped);
        } else if self.level > 0 {
            self.trial = Some(Trial {
                level: self.level,
                mean: trial.mean,
                windows: 0,
                frames: 0,
                seconds: 0.0,
            });
            self.level = self.one_up();
        } else {
            self.before = None;
            self.resting = self.rest;
            self.rest = (self.rest * 2).min(MAX_REST_WINDOWS);
        }
    }
}

/// `value` after `change`, within the setting's kind; unchanged where the kind refuses it.
fn changed(setting: Option<&Setting>, value: SettingValue, change: &StepChange) -> SettingValue {
    let Some(setting) = setting else {
        return value;
    };
    let number = |f: &dyn Fn(f64) -> f64| {
        let to = f(value.as_f64()?);
        Some(match &setting.kind {
            Kind::Int { min, max } => {
                SettingValue::Int((to.round() as i64).clamp(*min, (*max).max(*min)))
            }
            Kind::Float { min, max } => SettingValue::Float(to.clamp(*min, max.max(*min))),
            _ => return None,
        })
    };
    match change {
        StepChange::Set(to) => setting.kind.accept(to).ok(),
        StepChange::AtMost(most) => number(&|v| v.min(*most)),
        StepChange::Times(by) => number(&|v| v * by),
    }
    .unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST: f32 = 1.0 / 60.0;
    const SLOW: f32 = 1.0 / 30.0;

    fn governor(steps: usize) -> AutoQuality {
        AutoQuality::new(QualityLadder::new(
            (0..steps).map(|i| QualityStep::new(format!("step {i}"))),
        ))
    }

    /// Runs `seconds` of frames whose interval `at` gives for the level, and returns every level
    /// it moved to with the second it did.
    fn run(q: &mut AutoQuality, seconds: f32, at: impl Fn(usize) -> f32) -> Vec<(u32, usize)> {
        let (mut t, mut moves) = (0.0, Vec::new());
        while t < seconds {
            let interval_s = at(q.level());
            t += interval_s;
            let level = q.frame(FrameTime {
                interval_s,
                target_s: FAST,
                resolution_at_floor: false,
            });
            moves.extend(level.map(|l| (t.round() as u32, l)));
        }
        moves
    }

    #[test]
    fn slow_frames_step_down_until_they_are_fast() {
        let mut q = governor(5);
        // Two steps are enough.
        let cost = |level| if level < 2 { SLOW } else { FAST };
        let moves = run(&mut q, 12.0, cost);
        assert_eq!(moves.iter().map(|m| m.1).collect::<Vec<_>>(), [1, 2]);
        assert!(moves[1].0 <= 7, "{moves:?}");
        assert!(q.is_on("step 1") && !q.is_on("step 2"));
    }

    #[test]
    fn a_game_far_too_slow_steps_down_sooner() {
        // Seconds from the first step to the fourth, at 22 and at 46 frames a second.
        let down = |interval| {
            let moves = run(&mut governor(4), 20.0, |_| interval);
            assert!(moves[0].0 >= 2, "{moves:?}");
            moves[3].0 - moves[0].0
        };
        assert!((5..=7).contains(&down(1.0 / 22.0)));
        // Late frames only just past the target take their time.
        assert!((8..=10).contains(&down(1.0 / 46.0)));
    }

    #[test]
    fn recovery_steps_up_slowly_and_waits_longer_each_time_it_was_wrong() {
        let mut q = governor(5);
        run(&mut q, 8.0, |_| SLOW);
        let level = q.level();
        assert!(level >= 2);
        let moves = run(&mut q, 60.0, |_| FAST);
        assert_eq!(moves.last().unwrap().1, 0, "{moves:?}");
        assert!(moves[0].0 >= 10, "{moves:?}");

        // Fast only at step 1 and beyond: each try at 0 is taken back, and tried less often.
        let mut q = governor(5);
        let moves = run(&mut q, 600.0, |level| if level == 0 { SLOW } else { FAST });
        let tries: Vec<u32> = moves.iter().filter(|m| m.1 == 0).map(|m| m.0).collect();
        assert!((3..=8).contains(&tries.len()), "{tries:?}");
        let gaps: Vec<u32> = tries.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.windows(2).all(|g| g[1] >= g[0]), "{gaps:?}");
    }

    #[test]
    fn a_held_frame_rate_gets_its_quality_back() {
        // A browser at 30 whatever the game draws.
        let mut q = governor(3);
        let moves = run(&mut q, 60.0, |_| SLOW);
        assert_eq!(
            moves.iter().map(|m| m.1).collect::<Vec<_>>(),
            [1, 2, 3, 2, 1, 0],
            "one step at a time: {moves:?}"
        );
        assert!(q.resting());
        assert!(run(&mut q, 200.0, |_| SLOW).is_empty());
        // Steps that did help are kept, though the target was never met.
        let mut q = governor(3);
        run(&mut q, 60.0, |level| 1.0 / (20.0 + 5.0 * level as f32));
        assert_eq!((q.level(), q.resting()), (3, false));
    }

    #[test]
    fn steps_that_help_are_taken_again_when_the_scene_grew_heavier() {
        // Each step takes a tenth off, while the scene itself doubles its cost.
        let mut q = governor(3);
        let (mut t, mut moves) = (0.0f32, Vec::new());
        while t < 120.0 {
            let scene = 0.022 * (1.0 + t / 30.0).min(2.0);
            let interval_s = scene * 0.9f32.powi(q.level() as i32);
            t += interval_s;
            moves.extend(q.frame(FrameTime {
                interval_s,
                target_s: FAST,
                resolution_at_floor: false,
            }));
        }
        assert_eq!(moves, [1, 2, 3, 2, 3], "one back, and kept");
        assert!(!q.resting());
    }

    /// Runs `seconds` of frames that take `cost(level)` seconds at the chip's best, on a GPU that
    /// fills them and runs `slower(t)` times slower at second `t`, and returns the levels.
    fn run_on_a_chip(
        q: &mut AutoQuality,
        seconds: f32,
        cost: impl Fn(usize) -> f32,
        slower: impl Fn(f32) -> f32,
    ) -> Vec<usize> {
        let (mut t, mut moves) = (0.0, Vec::new());
        while t < seconds {
            let interval_s = cost(q.level()) * slower(t);
            q.gpu(GpuPace {
                frame_ms: interval_s * 950.0,
                fixed_ms: 0.5 * slower(t),
                work: 0,
            });
            t += interval_s;
            moves.extend(q.frame(FrameTime {
                interval_s,
                target_s: FAST,
                resolution_at_floor: false,
            }));
        }
        moves
    }

    #[test]
    fn a_chip_that_slows_itself_down_keeps_its_steps() {
        // As on the tablet this came from: fine for a while, then everything 2.3 times slower,
        // while each step takes 8% off.
        let cost = |level: usize| 0.016 * 0.92f32.powi(level as i32);
        let hot = |t: f32| if t < 60.0 { 1.0 } else { 2.3 };
        let mut q = governor(4);
        assert_eq!(run_on_a_chip(&mut q, 600.0, cost, hot), [1, 2, 3, 4]);
        assert!(!q.resting());
        assert!(
            matches!(q.take_note(), Some(QualityNote::ChipSlowed(x)) if (2.2..2.4).contains(&x))
        );
        assert_eq!(q.take_note(), None);
        // It cools down, and the steps come back one by one.
        let moves = run_on_a_chip(&mut q, 120.0, cost, |_| 1.0);
        assert_eq!(moves, [3, 2, 1, 0]);

        // The slowing goes on while the steps are taken: they are judged at the chip's own speed.
        let mut q = governor(4);
        let warming = |t: f32| 1.4 + (t / 20.0).min(1.0) * 0.5;
        let moves = run_on_a_chip(&mut q, 60.0, cost, warming);
        assert_eq!(moves, [1, 2, 3, 4], "{:?}", q.take_note());
    }

    #[test]
    fn a_chip_at_full_speed_or_with_little_to_do_gets_its_quality_back() {
        // Steps that change nothing, at a steady speed.
        let mut q = governor(3);
        let moves = run_on_a_chip(&mut q, 60.0, |_| SLOW, |_| 1.0);
        assert_eq!(moves, [1, 2, 3, 2, 1, 0]);
        assert_eq!(q.take_note(), Some(QualityNote::NoHelp));

        // A game the processor holds up: the chip idles down to a third of its speed.
        let mut q = governor(3);
        let (mut t, mut moves) = (0.0, Vec::new());
        while t < 90.0 {
            let interval_s = if t < 10.0 { FAST } else { SLOW };
            let idle = if t < 10.0 { 1.0 } else { 3.0 };
            q.gpu(GpuPace {
                frame_ms: 4.0 * idle,
                fixed_ms: 0.5 * idle,
                work: 0,
            });
            t += interval_s;
            moves.extend(q.frame(FrameTime {
                interval_s,
                target_s: FAST,
                resolution_at_floor: false,
            }));
        }
        assert_eq!(moves, [1, 2, 3, 2, 1, 0]);
        assert_eq!(q.chip_slowed(), None);
    }

    #[test]
    fn a_pass_that_does_other_work_is_not_a_slowed_chip() {
        // The player turns on sharpening: the fixed pass takes three times as long for good.
        let mut q = governor(3);
        let run = |q: &mut AutoQuality, seconds: usize, fixed_ms, work| {
            let mut moves = Vec::new();
            for _ in 0..seconds * 30 {
                q.gpu(GpuPace {
                    frame_ms: 32.0,
                    fixed_ms,
                    work,
                });
                moves.extend(q.frame(FrameTime {
                    interval_s: SLOW,
                    target_s: FAST,
                    resolution_at_floor: false,
                }));
            }
            moves
        };
        run(&mut q, 5, 0.5, 1);
        run(&mut q, 60, 1.5, 2);
        assert_eq!((q.chip_slowed(), q.level()), (None, 0));
        // Back at the first work and slower than it was: that is the chip.
        run(&mut q, 5, 1.0, 1);
        assert_eq!(q.chip_slowed(), Some(2.0));
    }

    #[test]
    fn a_90_hz_screen_held_to_60_is_not_slow() {
        let mut q = governor(3);
        for i in 0..2000 {
            let refreshes = 1 + i % 2;
            let frame = FrameTime {
                interval_s: refreshes as f32 / 90.0,
                target_s: FAST,
                resolution_at_floor: false,
            };
            assert_eq!(q.frame(frame), None);
        }
    }

    #[test]
    fn at_45_whole_refreshes_are_clearly_slow_or_clearly_not() {
        // The seconds at which it stepped, over a minute at Phone's target.
        let steps = |interval: &dyn Fn(usize) -> f32| {
            let (mut q, mut t, mut at) = (governor(4), 0.0, Vec::new());
            for i in 0.. {
                if t >= 60.0 || at.len() == 4 {
                    break;
                }
                let interval_s = interval(i);
                t += interval_s;
                let level = q.frame(FrameTime {
                    interval_s,
                    target_s: 1.0 / 45.0,
                    resolution_at_floor: false,
                });
                at.extend(level.map(|_| t));
            }
            at
        };
        let jitter = |i: usize| [-0.0007, 0.0007, 0.0][i % 3];
        // Two refreshes of a 90 Hz screen each frame, and one and two in turn.
        assert!(steps(&|i| 2.0 / 90.0 + jitter(i)).is_empty());
        assert!(steps(&|i| (1 + i % 2) as f32 / 90.0).is_empty());
        // Three refreshes: quickly down, whatever the jitter.
        let at = steps(&|i| 3.0 / 90.0 + jitter(i));
        assert_eq!(at.len(), 4);
        assert!(at[3] - at[0] < 7.0, "{at:?}");
    }

    #[test]
    fn hitches_and_pauses_are_not_slowness_but_a_crawl_is() {
        let mut q = governor(3);
        for i in 0..2000 {
            let hitch = i % 50 == 0;
            let frame = FrameTime {
                interval_s: if hitch { 0.4 } else { FAST },
                target_s: FAST,
                resolution_at_floor: false,
            };
            assert_eq!(q.frame(frame), None);
        }
        assert!(!run(&mut q, 30.0, |_| 0.5).is_empty());
    }

    #[test]
    fn no_step_up_while_resolution_has_no_room() {
        let mut q = governor(2);
        run(&mut q, 4.0, |_| SLOW);
        let level = q.level();
        for _ in 0..3000 {
            q.frame(FrameTime {
                interval_s: FAST,
                target_s: FAST,
                resolution_at_floor: true,
            });
        }
        assert_eq!(q.level(), level);
    }

    #[test]
    fn steps_that_change_nothing_are_passed_over() {
        let mut q = governor(4);
        q.counts = vec![false, true, false, true];
        let moves = run(&mut q, 9.0, |level| if level < 4 { SLOW } else { FAST });
        assert_eq!(moves.iter().map(|m| m.1).collect::<Vec<_>>(), [2, 4]);
        let moves = run(&mut q, 60.0, |_| FAST);
        assert_eq!(moves.iter().map(|m| m.1).collect::<Vec<_>>(), [2, 0]);
    }
}
