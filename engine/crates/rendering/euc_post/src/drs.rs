//! Dynamic resolution (POST-05): a controller that picks the render scale of the next frame
//! from the GPU time of a frame that has finished, so the GPU frame stays near a target.
//!
//! The controller is pure: it reads no clock and no device, so the same frame numbers, GPU
//! times and hints always give the same scales. [`DynamicResolution::update`] runs once a
//! frame; the post feature feeds it the renderer's whole-frame GPU time and answers the
//! renderer's render-scale hook with [`DynamicResolution::scale`].
//!
//! How it moves:
//! - **The timing is matched to its frame.** A GPU time arrives a few frames after its frame
//!   was drawn. The controller remembers the scale it gave each frame and judges a timing
//!   against the scale that frame was drawn at, never the current one, so the frames still in
//!   flight after a change are not counted again (the spec's known trap).
//! - **Cost follows the pixel count.** A frame drawn at scale `s` that took `t` ms would have
//!   met the target `T` at about `s·√(T/t)` (cost ∝ `s²`). With a fixed cost on top this still
//!   converges on the scale that meets the target, from either side and without overshoot.
//! - **Down at once, up gently.** When a frame needs a lower scale the estimate drops to it
//!   in one step; when there is room it moves [`DrsSettings::rise_rate`] of the way a frame.
//! - **Steps and hysteresis.** The scale handed out is a multiple of [`DRS_STEP`] (1/32),
//!   rounded down so a step never asks for more than the estimate, and it changes only when
//!   the estimate is [`DrsSettings::hysteresis`] or more away from it, so timing noise does
//!   not swing the image between two sizes.
//! - **Hints.** [`FrameCostHint::HeavyAhead`] drops the scale before an expensive frame, by at
//!   most [`DrsSettings::max_hint_drop`], and timings of frames before it do not raise the
//!   scale again; [`FrameCostHint::CameraCut`] discards timings of
//!   frames drawn before the cut, whose cost belongs to another shot.

use std::collections::VecDeque;

/// `r.post.drs`: dynamic resolution on or off.
pub const DRS: &str = "r.post.drs";
/// `r.post.drs_target_ms`: the GPU milliseconds a frame aims for.
pub const DRS_TARGET_MS: &str = "r.post.drs_target_ms";
/// `r.post.drs_min_scale`: the lowest render scale per axis.
pub const DRS_MIN_SCALE: &str = "r.post.drs_min_scale";
/// `r.post.drs_max_scale`: the highest render scale per axis.
pub const DRS_MAX_SCALE: &str = "r.post.drs_max_scale";
/// `r.post.drs_hysteresis`: the smallest change of the scale.
pub const DRS_HYSTERESIS: &str = "r.post.drs_hysteresis";

/// The scale handed out is a multiple of this (or a bound): 17 sizes from 0.5 to 1.
pub const DRS_STEP: f32 = 1.0 / 32.0;
/// The target is this share of the frame budget (15 ms of 16.7, 7.5 of 8.3), so the budget a
/// frame is over is `target / DRS_TARGET_SHARE`.
pub const DRS_TARGET_SHARE: f32 = 0.9;
/// Frames the controller remembers the scale of, to match a late timing with its frame. A
/// timing older than this is ignored.
pub const DRS_ISSUED_FRAMES: usize = 16;
/// Frames of history [`DynamicResolution::report`] keeps.
pub const DRS_REPORT_FRAMES: usize = 240;

/// How dynamic resolution moves the render scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrsSettings {
    /// On or off (`r.post.drs`). Off by default on a stack, so previews and captures that apply
    /// no settings keep `r.post.scale`; games get the catalogue's default when they apply
    /// settings.
    pub enabled: bool,
    /// GPU milliseconds a frame aims for (`r.post.drs_target_ms`).
    pub target_gpu_ms: f32,
    /// Lowest render scale per axis (`r.post.drs_min_scale`).
    pub min_scale: f32,
    /// Highest render scale per axis (`r.post.drs_max_scale`).
    pub max_scale: f32,
    /// Smallest change of the scale, in scale units (`r.post.drs_hysteresis`).
    pub hysteresis: f32,
    /// Share of the way to a higher estimate taken each measured frame, 0 to 1.
    pub rise_rate: f32,
    /// Largest share a [`FrameCostHint::HeavyAhead`] drops the scale by.
    pub max_hint_drop: f32,
}

impl Default for DrsSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            target_gpu_ms: 15.0,
            min_scale: 0.5,
            max_scale: 1.0,
            hysteresis: 0.02,
            rise_rate: 0.25,
            max_hint_drop: 0.1,
        }
    }
}

impl DrsSettings {
    /// The lowest and highest scale: the minimum within 0.25 to 1, the maximum within the
    /// minimum to 1.
    pub fn bounds(&self) -> (f32, f32) {
        let lo = finite_or(self.min_scale, 0.5).clamp(0.25, 1.0);
        let hi = finite_or(self.max_scale, 1.0).clamp(lo, 1.0);
        (lo, hi)
    }

    /// The target, at least 0.1 ms.
    pub fn target(&self) -> f32 {
        finite_or(self.target_gpu_ms, 15.0).max(0.1)
    }

    /// The frame budget the target is a share of: a frame over it counts as over budget.
    pub fn budget_ms(&self) -> f32 {
        self.target() / DRS_TARGET_SHARE
    }
}

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

/// What the caller knows about the frames ahead.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum FrameCostHint {
    #[default]
    None,
    /// The next frame costs about this many more GPU milliseconds (a large explosion, a cut
    /// to a dense view): the scale drops ahead of it, by at most `max_hint_drop`.
    HeavyAhead { expected_extra_ms: f32 },
    /// The camera cut: timings of frames drawn before this one are ignored.
    CameraCut,
}

/// One finished frame's GPU time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuFrameSample {
    /// The frame the time was measured on.
    pub frame: u64,
    pub gpu_ms: f32,
}

/// One frame of the controller, for reports and overlays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrsSample {
    /// The frame the scale was handed out for.
    pub frame: u64,
    pub scale: f32,
    /// The timing the controller used this frame, if one landed.
    pub measured: Option<GpuFrameSample>,
}

/// What the controller has done lately (`post.drs_stats` in the spec's agent surface).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrsReport {
    pub enabled: bool,
    pub scale: f32,
    /// The continuous estimate the scale follows.
    pub estimate: f32,
    pub target_gpu_ms: f32,
    pub budget_ms: f32,
    /// The last [`DRS_REPORT_FRAMES`] frames, oldest first.
    pub samples: Vec<DrsSample>,
    /// Measured frames over the budget among `samples`.
    pub over_budget_frames: u32,
    /// The longest run of consecutive measured frames over budget since the start.
    pub longest_over_budget_run: u32,
    /// Times the scale changed since the start.
    pub scale_changes: u64,
}

/// The dynamic resolution controller. Deterministic: its scales depend only on the calls made.
#[derive(Clone, Debug, PartialEq)]
pub struct DynamicResolution {
    settings: DrsSettings,
    /// The scale it starts at, and stays at while no GPU time has landed.
    start: f32,
    scale: f32,
    estimate: f32,
    /// The scale handed out for each recent frame, oldest first.
    issued: VecDeque<(u64, f32)>,
    /// The newest frame whose timing was used.
    newest_measured: Option<u64>,
    /// The scale and GPU time of that frame, for hints.
    last_measure: Option<(f32, f32)>,
    /// Timings of frames before this one are ignored (a camera cut).
    cut: Option<u64>,
    /// A heavy frame was announced for this frame: timings of earlier frames do not raise the
    /// scale, since they do not carry its cost.
    hold: Option<u64>,
    samples: VecDeque<DrsSample>,
    over_run: u32,
    longest_over_run: u32,
    changes: u64,
}

impl Default for DynamicResolution {
    fn default() -> Self {
        Self::new(DrsSettings::default(), 1.0)
    }
}

impl DynamicResolution {
    /// A controller that starts at `start` (pulled into its bounds and onto a step).
    pub fn new(settings: DrsSettings, start: f32) -> Self {
        let scale = start_scale(&settings, start);
        Self {
            settings,
            start,
            scale,
            estimate: scale,
            issued: VecDeque::new(),
            newest_measured: None,
            last_measure: None,
            cut: None,
            hold: None,
            samples: VecDeque::new(),
            over_run: 0,
            longest_over_run: 0,
            changes: 0,
        }
    }

    pub fn settings(&self) -> DrsSettings {
        self.settings
    }

    /// Takes new settings. Turning it on starts again from `start`, and so does a new `start`
    /// while no GPU time has landed (a browser without timestamps gives none, and there
    /// `r.post.scale` is the scale); otherwise the scale and the estimate are pulled inside the
    /// new bounds and the history is kept.
    pub fn configure(&mut self, settings: DrsSettings, start: f32) {
        let moved = start != self.start && self.newest_measured.is_none();
        self.start = start;
        if settings == self.settings && !moved {
            return;
        }
        if settings.enabled && !self.settings.enabled {
            *self = Self::new(settings, start);
            return;
        }
        self.settings = settings;
        let (lo, hi) = settings.bounds();
        let scale = match moved {
            true => start_scale(&settings, start),
            false => self.scale.clamp(lo, hi),
        };
        if scale != self.scale {
            self.changes += 1;
        }
        self.scale = scale;
        self.estimate = match moved {
            true => scale,
            false => self.estimate.clamp(lo, hi),
        };
    }

    /// Whether GPU times hold the scale at its lowest bound: it has no more to give.
    pub fn at_floor(&self) -> bool {
        let (lo, hi) = self.settings.bounds();
        self.settings.enabled && self.newest_measured.is_some() && lo < hi && self.scale <= lo
    }

    /// The scale handed out for the newest frame.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The continuous estimate the scale follows.
    pub fn estimate(&self) -> f32 {
        self.estimate
    }

    /// The scale `frame` was drawn at, while the controller remembers it.
    pub fn scale_of(&self, frame: u64) -> Option<f32> {
        self.issued
            .iter()
            .rev()
            .find(|(f, _)| *f == frame)
            .map(|(_, s)| *s)
    }

    /// The scale for `frame`, from the newest finished frame's GPU time (`sample`, if one
    /// landed) and what the caller knows about the frames ahead. Call once a frame, with
    /// rising frame numbers; a sample no newer than the last one used is ignored, as is one
    /// for a frame the controller did not hand a scale to.
    pub fn update(
        &mut self,
        frame: u64,
        sample: Option<GpuFrameSample>,
        hint: FrameCostHint,
    ) -> f32 {
        let settings = self.settings;
        let (lo, hi) = settings.bounds();
        let target = settings.target();
        if hint == FrameCostHint::CameraCut {
            self.cut = Some(frame);
        }
        let mut used = None;
        if let Some(s) = sample
            && s.gpu_ms.is_finite()
            && s.gpu_ms > 0.0
            && self.newest_measured.is_none_or(|n| s.frame > n)
            && self.cut.is_none_or(|c| s.frame >= c)
            && let Some(drawn) = self.scale_of(s.frame)
        {
            self.newest_measured = Some(s.frame);
            self.last_measure = Some((drawn, s.gpu_ms));
            let wanted = (drawn * (target / s.gpu_ms).sqrt()).clamp(lo, hi);
            let mut rise = finite_or(settings.rise_rate, 0.25).clamp(0.0, 1.0);
            match self.hold {
                Some(h) if s.frame < h => rise = 0.0,
                Some(_) => self.hold = None,
                None => {}
            }
            self.estimate = if wanted < self.estimate {
                wanted
            } else {
                self.estimate + rise * (wanted - self.estimate)
            };
            if s.gpu_ms > settings.budget_ms() {
                self.over_run += 1;
                self.longest_over_run = self.longest_over_run.max(self.over_run);
            } else {
                self.over_run = 0;
            }
            used = Some(s);
        }
        // A heavy frame ahead: drop by what the extra cost needs, at most `max_hint_drop`.
        let mut hinted = false;
        if let FrameCostHint::HeavyAhead { expected_extra_ms } = hint
            && expected_extra_ms.is_finite()
            && expected_extra_ms > 0.0
        {
            let now_ms = match self.last_measure {
                Some((drawn, ms)) => ms * (self.scale / drawn).powi(2),
                None => target,
            };
            let floor = self.scale * (1.0 - settings.max_hint_drop.clamp(0.0, 1.0));
            let wanted = (self.scale * (target / (now_ms + expected_extra_ms)).sqrt())
                .max(floor)
                .clamp(lo, hi);
            if wanted < self.estimate {
                self.estimate = wanted;
                hinted = true;
            }
            self.hold = Some(frame);
        }
        self.estimate = self.estimate.clamp(lo, hi);
        // The highest bound need not be a step: an estimate at it (or a rise that has all but
        // reached it) asks for it.
        let candidate = if self.estimate >= hi - 1.0e-3 {
            hi
        } else {
            step_down(self.estimate).clamp(lo, hi)
        };
        let hysteresis = finite_or(settings.hysteresis, 0.02).max(0.0);
        let falls = candidate < self.scale && (hinted || self.scale - self.estimate >= hysteresis);
        let rises = candidate > self.scale && self.estimate - self.scale >= hysteresis;
        let next = if falls || rises {
            candidate
        } else {
            self.scale.clamp(lo, hi)
        };
        if next != self.scale {
            self.changes += 1;
        }
        self.scale = next;
        self.issued.push_back((frame, next));
        while self.issued.len() > DRS_ISSUED_FRAMES {
            self.issued.pop_front();
        }
        self.samples.push_back(DrsSample {
            frame,
            scale: next,
            measured: used,
        });
        while self.samples.len() > DRS_REPORT_FRAMES {
            self.samples.pop_front();
        }
        next
    }

    /// The last frames' scales and timings, and the counts overlays and tools show.
    pub fn report(&self) -> DrsReport {
        let budget = self.settings.budget_ms();
        DrsReport {
            enabled: self.settings.enabled,
            scale: self.scale,
            estimate: self.estimate,
            target_gpu_ms: self.settings.target(),
            budget_ms: budget,
            samples: self.samples.iter().copied().collect(),
            over_budget_frames: self
                .samples
                .iter()
                .filter(|s| s.measured.is_some_and(|m| m.gpu_ms > budget))
                .count() as u32,
            longest_over_budget_run: self.longest_over_run,
            scale_changes: self.changes,
        }
    }
}

/// `start` inside the bounds and on a step (rounded to the nearest step, then into the
/// bounds).
fn start_scale(settings: &DrsSettings, start: f32) -> f32 {
    let (lo, hi) = settings.bounds();
    let start = finite_or(start, hi);
    ((start / DRS_STEP).round() * DRS_STEP).clamp(lo, hi)
}

/// The largest multiple of [`DRS_STEP`] at or below `scale` (with a little slack for a value
/// a rounding error below a step).
pub fn step_down(scale: f32) -> f32 {
    (scale / DRS_STEP + 1.0e-4).floor() * DRS_STEP
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A GPU whose frame costs `fixed + per_frame · scale²` ms plus a spike, whose timing comes
    /// back `delay` frames after the frame it measures: the scale for frame `f` is chosen with
    /// the timing of frame `f − delay` (3 matches the spec's "scale(N+1) from frame N−2").
    struct Sim {
        drs: DynamicResolution,
        fixed: f32,
        per_frame: f32,
        delay: u64,
        frame: u64,
        costs: Vec<f32>,
        scales: Vec<f32>,
        /// Relative noise of each timing, ± this, from a fixed sequence.
        noise: f32,
        seed: u32,
    }

    impl Sim {
        fn new(settings: DrsSettings, start: f32, fixed: f32, per_frame: f32) -> Self {
            Self {
                drs: DynamicResolution::new(settings, start),
                fixed,
                per_frame,
                delay: 3,
                frame: 0,
                costs: Vec::new(),
                scales: Vec::new(),
                noise: 0.0,
                seed: 0x9e37_79b9,
            }
        }

        fn noise(&mut self) -> f32 {
            // xorshift32: a fixed sequence, the same every run.
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 17;
            self.seed ^= self.seed << 5;
            (self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * self.noise
        }

        fn step(&mut self, hint: FrameCostHint) -> f32 {
            let sample = self
                .frame
                .checked_sub(self.delay)
                .and_then(|f| self.costs.get(f as usize).map(|ms| (f, *ms)))
                .map(|(frame, gpu_ms)| GpuFrameSample { frame, gpu_ms });
            let scale = self.drs.update(self.frame, sample, hint);
            let n = self.noise();
            let cost = (self.fixed + self.per_frame * scale * scale) * (1.0 + n);
            self.costs.push(cost);
            self.scales.push(scale);
            self.frame += 1;
            scale
        }

        fn run(&mut self, frames: u32) {
            for _ in 0..frames {
                self.step(FrameCostHint::None);
            }
        }

        /// The longest run of consecutive frames whose cost was over `budget`, from `from` on.
        fn longest_over(&self, from: usize, budget: f32) -> usize {
            let mut longest = 0;
            let mut run = 0;
            for c in &self.costs[from..] {
                run = if *c > budget { run + 1 } else { 0 };
                longest = longest.max(run);
            }
            longest
        }
    }

    fn on() -> DrsSettings {
        DrsSettings {
            enabled: true,
            ..DrsSettings::default()
        }
    }

    fn on_step(s: f32, lo: f32, hi: f32) -> bool {
        let k = s / DRS_STEP;
        (k - k.round()).abs() < 1e-4 || s == lo || s == hi
    }

    #[test]
    fn a_steady_load_settles_under_the_target_and_stays() {
        // 3 ms fixed and 20 ms at full scale: 15 ms is met at √(12/20) ≈ 0.775.
        let mut sim = Sim::new(on(), 1.0, 3.0, 20.0);
        sim.run(120);
        let settled = &sim.scales[60..];
        assert!(settled.iter().all(|s| *s == settled[0]), "{settled:?}");
        let cost = sim.costs[119];
        assert!((15.0 * 0.85..=15.0 * 1.04).contains(&cost), "cost {cost}");
        assert!(sim.longest_over(10, on().budget_ms()) == 0);
        // From below it climbs to the same step or one below it, never past the target.
        let mut low = Sim::new(on(), 0.5, 3.0, 20.0);
        low.run(120);
        let s = low.scales[119];
        assert!(
            s == settled[0] || s == settled[0] - DRS_STEP,
            "{s} vs {}",
            settled[0]
        );
        assert!(
            low.costs.iter().all(|c| *c <= on().budget_ms()),
            "{:?}",
            low.costs
        );
    }

    /// The spec's `test_drs_steady`: under timing noise the scale holds still.
    #[test]
    fn timing_noise_moves_the_scale_by_less_than_two_percent() {
        for (fixed, per_frame) in [(3.0, 20.0), (1.0, 30.0), (6.0, 12.0)] {
            let mut sim = Sim::new(on(), 1.0, fixed, per_frame);
            sim.noise = 0.03;
            sim.run(300);
            let tail = &sim.scales[60..];
            let max = tail.iter().copied().fold(f32::MIN, f32::max);
            let min = tail.iter().copied().fold(f32::MAX, f32::min);
            let mean = tail.iter().sum::<f32>() / tail.len() as f32;
            let amplitude = (max - min) / 2.0 / mean;
            assert!(
                amplitude <= 0.02,
                "{fixed}+{per_frame}: amplitude {amplitude}"
            );
        }
    }

    /// The spec's `test_drs_spike`.
    #[test]
    fn a_spike_is_over_budget_only_until_its_timing_lands() {
        let budget = on().budget_ms();
        // 15 ms at full scale, then 40% more GPU work from frame 60.
        let mut sim = Sim::new(on(), 1.0, 3.0, 12.0);
        sim.run(60);
        assert_eq!(sim.scales[59], 1.0);
        sim.per_frame = 12.0 * 1.4;
        sim.run(60);
        // The spike's own frame and the two after it are drawn before its timing lands.
        let over = sim.longest_over(60, budget);
        assert_eq!(over, sim.delay as usize, "costs {:?}", &sim.costs[58..70]);
        assert!(over <= 4, "the spec's hard limit");
        assert!(
            sim.scales[60 + sim.delay as usize] < 1.0,
            "reacts on the frame it can"
        );
        assert!(sim.costs[64..].iter().all(|c| *c <= budget));
        // The two frames still in flight at the old scale do not drop it again.
        let first = sim.scales[63];
        assert!(
            sim.scales[63..70].iter().all(|s| *s == first),
            "{:?}",
            &sim.scales[60..70]
        );
        // The same spike announced a frame ahead is never over budget.
        let mut hinted = Sim::new(on(), 1.0, 3.0, 12.0);
        hinted.run(60);
        hinted.per_frame = 12.0 * 1.4;
        hinted.step(FrameCostHint::HeavyAhead {
            expected_extra_ms: 12.0 * 0.4,
        });
        hinted.run(59);
        assert_eq!(
            hinted.longest_over(60, budget),
            0,
            "{:?}",
            &hinted.costs[58..66]
        );
        assert_eq!(hinted.drs.report().longest_over_budget_run, 0);
        assert_eq!(sim.drs.report().longest_over_budget_run, 3);
    }

    #[test]
    fn a_ramp_is_followed_one_way_without_overshoot() {
        let mut sim = Sim::new(on(), 1.0, 2.0, 10.0);
        // Rising load, then falling.
        for i in 0..200 {
            sim.per_frame = 10.0 + i as f32 * 0.1;
            sim.step(FrameCostHint::None);
        }
        let falling = &sim.scales[..200];
        assert!(
            falling.windows(2).all(|w| w[1] <= w[0]),
            "never up while load rises"
        );
        assert!(falling[199] < 0.75, "{}", falling[199]);
        for i in 0..200 {
            sim.per_frame = 30.0 - i as f32 * 0.1;
            sim.step(FrameCostHint::None);
        }
        let rising = &sim.scales[200..];
        assert!(
            rising.windows(2).all(|w| w[1] >= w[0]),
            "never down while load falls"
        );
        assert!(sim.longest_over(0, on().budget_ms()) <= 3);
    }

    #[test]
    fn the_timing_delay_does_not_make_it_oscillate() {
        // A big drop in load: the scale climbs without passing the step that meets the target,
        // with timings 3 and 6 frames late.
        for delay in [1, 3, 6] {
            let mut sim = Sim::new(on(), 0.5, 1.0, 14.0);
            sim.delay = delay;
            sim.run(200);
            let rises = sim.scales.windows(2).all(|w| w[1] >= w[0]);
            assert!(rises, "delay {delay}: {:?}", sim.scales);
            assert!(sim.costs.iter().all(|c| *c <= 15.0 * 1.04), "delay {delay}");
            // A big rise in load: one drop, then still.
            let mut sim = Sim::new(on(), 1.0, 1.0, 14.0);
            sim.delay = delay;
            sim.run(30);
            sim.per_frame = 30.0;
            sim.run(100);
            let after = &sim.scales[30..];
            assert!(
                after.windows(2).all(|w| w[1] <= w[0]),
                "delay {delay}: {after:?}"
            );
            let changes = after.windows(2).filter(|w| w[1] != w[0]).count();
            assert!(changes <= 2, "delay {delay}: {changes} changes {after:?}");
        }
    }

    #[test]
    fn the_scale_stays_in_its_bounds_and_on_steps() {
        let settings = DrsSettings {
            min_scale: 0.6,
            max_scale: 0.9,
            ..on()
        };
        let mut heavy = Sim::new(settings, 1.0, 10.0, 100.0);
        heavy.run(60);
        assert_eq!(heavy.scales[0], 0.9, "the start is pulled inside");
        assert_eq!(heavy.scales[59], 0.6);
        let mut light = Sim::new(settings, 0.6, 1.0, 1.0);
        light.run(120);
        assert_eq!(light.scales[119], 0.9);
        for s in heavy.scales.iter().chain(&light.scales) {
            assert!((0.6..=0.9).contains(s) && on_step(*s, 0.6, 0.9), "{s}");
        }
        // Nonsense bounds and targets still give a scale in (0, 1].
        let odd = DrsSettings {
            min_scale: f32::NAN,
            max_scale: 0.1,
            target_gpu_ms: -3.0,
            ..on()
        };
        let mut drs = DynamicResolution::new(odd, 7.0);
        let s = drs.update(0, None, FrameCostHint::None);
        assert!(s > 0.0 && s <= 1.0, "{s}");
    }

    #[test]
    fn small_changes_are_held_by_the_hysteresis() {
        let mut drs = DynamicResolution::new(on(), 0.75);
        drs.update(0, None, FrameCostHint::None);
        // 4% over the target wants about 2% less scale: held.
        drs.update(
            1,
            Some(GpuFrameSample {
                frame: 0,
                gpu_ms: 15.6,
            }),
            FrameCostHint::None,
        );
        assert_eq!(drs.scale(), 0.75);
        assert!(drs.estimate() < 0.75);
        // 12% over wants about 6% less: dropped to the step below the estimate.
        drs.update(
            2,
            Some(GpuFrameSample {
                frame: 1,
                gpu_ms: 16.8,
            }),
            FrameCostHint::None,
        );
        let wanted = 0.75 * (15.0f32 / 16.8).sqrt();
        assert_eq!(drs.scale(), step_down(wanted));
        // With no hysteresis the first change would have been taken.
        let mut eager = DynamicResolution::new(
            DrsSettings {
                hysteresis: 0.0,
                ..on()
            },
            0.75,
        );
        eager.update(0, None, FrameCostHint::None);
        eager.update(
            1,
            Some(GpuFrameSample {
                frame: 0,
                gpu_ms: 15.6,
            }),
            FrameCostHint::None,
        );
        assert!(eager.scale() < 0.75);
    }

    #[test]
    fn the_same_inputs_give_the_same_scales() {
        let run = || {
            let mut sim = Sim::new(on(), 0.8, 2.5, 18.0);
            sim.noise = 0.05;
            for i in 0..300 {
                sim.per_frame = 18.0 + ((i / 40) % 3) as f32 * 4.0;
                let hint = if i % 97 == 0 {
                    FrameCostHint::HeavyAhead {
                        expected_extra_ms: 3.0,
                    }
                } else if i % 131 == 0 {
                    FrameCostHint::CameraCut
                } else {
                    FrameCostHint::None
                };
                sim.step(hint);
            }
            (sim.scales, sim.drs.report())
        };
        let (a, ra) = run();
        let (b, rb) = run();
        assert_eq!(
            a.iter().map(|s| s.to_bits()).collect::<Vec<_>>(),
            b.iter().map(|s| s.to_bits()).collect::<Vec<_>>()
        );
        assert_eq!(ra, rb);
    }

    #[test]
    fn a_heavy_frame_hint_drops_the_scale_by_at_most_its_limit() {
        let mut sim = Sim::new(on(), 1.0, 3.0, 12.0);
        sim.run(30);
        let before = sim.drs.scale();
        let s = sim.step(FrameCostHint::HeavyAhead {
            expected_extra_ms: 100.0,
        });
        assert!(
            s < before && s >= before * 0.9 - DRS_STEP,
            "{before} -> {s}"
        );
        // A hint with no time behind it changes nothing.
        let mut quiet = Sim::new(on(), 1.0, 3.0, 12.0);
        quiet.run(30);
        let s = quiet.step(FrameCostHint::HeavyAhead {
            expected_extra_ms: f32::NAN,
        });
        assert_eq!(s, 1.0);
    }

    #[test]
    fn a_camera_cut_ignores_timings_from_before_it() {
        let mut drs = DynamicResolution::new(on(), 1.0);
        for f in 0..4 {
            drs.update(f, None, FrameCostHint::None);
        }
        drs.update(4, None, FrameCostHint::CameraCut);
        // A slow frame from before the cut lands: ignored.
        drs.update(
            5,
            Some(GpuFrameSample {
                frame: 2,
                gpu_ms: 40.0,
            }),
            FrameCostHint::None,
        );
        assert_eq!(drs.scale(), 1.0);
        // One from after it is used.
        drs.update(
            6,
            Some(GpuFrameSample {
                frame: 4,
                gpu_ms: 40.0,
            }),
            FrameCostHint::None,
        );
        assert!(drs.scale() < 0.7, "{}", drs.scale());
    }

    #[test]
    fn unusable_timings_are_ignored() {
        let mut drs = DynamicResolution::new(on(), 1.0);
        drs.update(10, None, FrameCostHint::None);
        for bad in [
            GpuFrameSample {
                frame: 3,
                gpu_ms: 50.0,
            }, // a frame it never scaled
            GpuFrameSample {
                frame: 10,
                gpu_ms: 0.0,
            }, // no time
            GpuFrameSample {
                frame: 10,
                gpu_ms: f32::INFINITY,
            },
            GpuFrameSample {
                frame: 10,
                gpu_ms: -1.0,
            },
        ] {
            drs.update(11, Some(bad), FrameCostHint::None);
            assert_eq!(drs.scale(), 1.0, "{bad:?}");
        }
        // A timing already used is not used again.
        let mut drs = DynamicResolution::new(on(), 1.0);
        drs.update(0, None, FrameCostHint::None);
        drs.update(
            1,
            Some(GpuFrameSample {
                frame: 0,
                gpu_ms: 30.0,
            }),
            FrameCostHint::None,
        );
        let after = drs.estimate();
        drs.update(
            2,
            Some(GpuFrameSample {
                frame: 0,
                gpu_ms: 30.0,
            }),
            FrameCostHint::None,
        );
        assert_eq!(drs.estimate(), after);
        assert_eq!(drs.report().samples[2].measured, None);
    }

    #[test]
    fn reconfiguring_keeps_the_scale_inside_the_new_bounds() {
        let mut drs = DynamicResolution::new(on(), 1.0);
        drs.update(0, None, FrameCostHint::None);
        drs.configure(
            DrsSettings {
                max_scale: 0.8,
                ..on()
            },
            1.0,
        );
        assert_eq!(drs.scale(), 0.8);
        // Off and on again starts from the given scale.
        drs.configure(DrsSettings::default(), 1.0);
        drs.configure(on(), 0.67);
        assert_eq!(drs.scale(), step_down(0.67 + DRS_STEP / 2.0));
        assert!(drs.report().samples.is_empty());
    }

    #[test]
    fn steps_round_down() {
        assert_eq!(step_down(1.0), 1.0);
        assert_eq!(step_down(0.999), 0.96875);
        assert_eq!(step_down(0.5), 0.5);
        assert_eq!(step_down(0.5 - 1e-7), 0.5, "a rounding error below a step");
        assert_eq!(on().budget_ms(), 15.0 / 0.9);
    }

    #[test]
    fn with_no_gpu_times_the_scale_follows_its_start() {
        let on = DrsSettings {
            enabled: true,
            ..DrsSettings::default()
        };
        let mut c = DynamicResolution::new(on, 0.75);
        assert_eq!(c.update(0, None, FrameCostHint::None), 0.75);
        c.configure(on, 0.625);
        assert_eq!(c.update(1, None, FrameCostHint::None), 0.625);
        assert!(!c.at_floor());
        let slow = |frame| {
            Some(GpuFrameSample {
                frame,
                gpu_ms: 90.0,
            })
        };
        assert_eq!(c.update(2, slow(1), FrameCostHint::None), 0.5);
        assert!(c.at_floor());
        // From the first time on the controller is in charge.
        c.configure(on, 1.0);
        assert_eq!(c.scale(), 0.5);
    }
}
