//! Sequences as streaming sources (NARR-08): a cinematic tells world partition where its camera
//! is going, so the cells of the next shot are resident before the cut.
//!
//! [`Sequence::streaming_source`] is a [`StreamingSource`] at the camera's position at a time,
//! with [`SourcePriority::Cinematic`] and [`MotionModel::Scripted`]: its `future` holds where
//! the camera will be every `step_s` up to `lookahead_s` ahead, and at every shot start and rail
//! start in that window, so a cut's far side is asked for before the cut. The planner reads
//! only the entries within its own look-ahead and at most `MAX_LOOKAHEAD_SAMPLES` of them, so
//! cuts go in first and steady samples fill what is left. Sequence positions are local; the
//! source places them at `anchor`. Called at time 0 before [`Sequencer::play`], it is the
//! prefetch: a game spawns the source, waits on `is_region_ready` (up to
//! `narrative.prefetch_wait_s`), then plays. From the partition's next update after the source is
//! spawned, that covers the cells and the HLOD proxies these samples see.

use euc_math::{Vec3, WorldPos};
use euc_reflect::settings::{Resolved, SettingValue};
use euc_world::{MotionModel, SourcePriority, StreamingSource, MAX_LOOKAHEAD_SAMPLES};

use crate::{Sequence, Sequencer};

/// How far ahead a sequence's streaming source looks, in seconds.
pub const SETTING_CINEMATIC_LOOKAHEAD_S: &str = "narrative.cinematic_lookahead_s";
/// How often it samples the camera between cuts, in seconds.
pub const SETTING_CINEMATIC_SAMPLE_STEP_S: &str = "narrative.cinematic_sample_step_s";

/// How a sequence streams.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CinematicStreaming {
    /// Where the sequence's local origin is in the world.
    pub anchor: WorldPos,
    pub lookahead_s: f64,
    pub step_s: f64,
    pub radius_scale: f32,
}

impl Default for CinematicStreaming {
    /// At the world origin, 6 s ahead every 0.5 s, at the default radii.
    fn default() -> Self {
        Self {
            anchor: WorldPos::ORIGIN,
            lookahead_s: 6.0,
            step_s: 0.5,
            radius_scale: 1.0,
        }
    }
}

impl CinematicStreaming {
    /// The defaults with the settings `values` holds.
    pub fn from_settings(values: &Resolved) -> Self {
        Self::from_values(|key| values.get(key).cloned())
    }

    /// The defaults with the values `get` gives for the setting keys.
    pub fn from_values(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        let num = |key: &str| get(key).and_then(|v| v.as_f64()).filter(|v| v.is_finite());
        if let Some(v) = num(SETTING_CINEMATIC_LOOKAHEAD_S).filter(|v| *v >= 0.0) {
            s.lookahead_s = v;
        }
        if let Some(v) = num(SETTING_CINEMATIC_SAMPLE_STEP_S).filter(|v| *v > 0.0) {
            s.step_s = v;
        }
        s
    }

    pub fn at(mut self, anchor: WorldPos) -> Self {
        self.anchor = anchor;
        self
    }
}

impl Sequence {
    /// The streaming source for the camera at `t` seconds, looking ahead as `how` says.
    pub fn streaming_source(&self, t: f64, how: &CinematicStreaming) -> StreamingSource {
        let splines = self.rail_splines().unwrap_or_default();
        self.streaming_source_on(t, how, &splines)
    }

    pub(crate) fn streaming_source_on(
        &self,
        t: f64,
        how: &CinematicStreaming,
        splines: &[euc_math::Spline],
    ) -> StreamingSource {
        let t = if t.is_finite() {
            t.clamp(0.0, self.length_s)
        } else {
            0.0
        };
        let place = |local: Vec3| how.anchor.offset(local);
        let mut source = StreamingSource::new(
            place(self.camera_on(t, splines).position),
            SourcePriority::Cinematic,
        );
        source.motion = MotionModel::Scripted;
        source.radius_scale = how.radius_scale;
        let horizon = (t + how.lookahead_s.max(0.0)).min(self.length_s);
        // Cuts and rail starts first: the planner keeps the first entries it is given.
        let mut times: Vec<f64> = self
            .shots
            .iter()
            .map(|s| s.start_s)
            .chain(self.rails.iter().map(|r| r.start_s))
            .filter(|&s| s > t && s <= horizon)
            .collect();
        times.sort_by(f64::total_cmp);
        times.dedup();
        times.truncate(MAX_LOOKAHEAD_SAMPLES);
        let cuts = times.len();
        if how.step_s > 0.0 {
            let mut k = 1u32;
            while times.len() < MAX_LOOKAHEAD_SAMPLES {
                let s = t + how.step_s * f64::from(k);
                if s > horizon {
                    break;
                }
                if !times[..cuts].contains(&s) {
                    times.push(s);
                }
                k += 1;
            }
        }
        times.sort_by(f64::total_cmp);
        source.future = times
            .into_iter()
            .map(|s| ((s - t) as f32, place(self.camera_on(s, splines).position)))
            .collect();
        source
    }
}

impl Sequencer {
    /// The streaming source for the playing sequence at its time, or None when nothing plays.
    pub fn streaming_source(&self, how: &CinematicStreaming) -> Option<StreamingSource> {
        let seq = self.sequence.as_ref()?;
        Some(seq.streaming_source_on(self.time_s, how, &self.splines))
    }
}
