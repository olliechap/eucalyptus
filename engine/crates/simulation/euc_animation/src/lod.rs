//! LOD update rates (ANIM-07): far characters evaluate their graph every 2nd or 4th tick and
//! show a pose interpolated between their last two evaluations in between.
//!
//! A character's [`AnimLod`] comes from its [`AnimLodPin`] when it has one, else from its
//! distance to the [`AnimLodViewer`] against `anim.lod_distances_m.*`. Without a viewer every
//! character is [`AnimLod::Full`]: a server has no viewer, so it evaluates every bone a hit can
//! test at the full rate. A character at Half or Quarter carries an [`AnimLodState`]: its graph
//! runs on its turn with the time since its last turn, so graph time never drifts, and the ticks
//! in between blend from the previous evaluation toward the latest, which shows the pose up to
//! three ticks late. Foot IK runs only at Full. Notifies and root motion come out on the
//! evaluated ticks and cover the whole time since the last one.
//!
//! [`PhaseOnly`] is the crowd form: a clip, a phase and a rate on an entity with no graph,
//! advanced in place each tick. Characters with a graph never go below Quarter.

use std::sync::Arc;

use euc_ecs::{Component, Entity, Resource};
use euc_math::WorldPos;

use crate::{AnimClip, Pose};

/// How often a character's graph runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum AnimLod {
    /// Every tick.
    #[default]
    Full,
    /// Every 2nd tick.
    Half,
    /// Every 4th tick.
    Quarter,
    /// No graph: the clip's phase advances ([`PhaseOnly`]).
    PhaseOnly,
}

impl AnimLod {
    /// Ticks between evaluations.
    pub fn period(self) -> u32 {
        match self {
            Self::Full => 1,
            Self::Half => 2,
            Self::Quarter | Self::PhaseOnly => 4,
        }
    }

    /// Index into [`crate::AnimStats::lods`].
    pub fn index(self) -> usize {
        self as usize
    }
}

/// Where each rate ends, in metres from the viewer (`anim.lod_distances_m.*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimLodDistances {
    pub full: f32,
    pub half: f32,
    pub quarter: f32,
}

impl Default for AnimLodDistances {
    fn default() -> Self {
        Self {
            full: 8.0,
            half: 25.0,
            quarter: 80.0,
        }
    }
}

impl AnimLodDistances {
    /// The rate for a character `distance` metres away.
    pub fn lod_at(&self, distance: f64) -> AnimLod {
        if distance <= f64::from(self.full) {
            AnimLod::Full
        } else if distance <= f64::from(self.half) {
            AnimLod::Half
        } else if distance <= f64::from(self.quarter) {
            AnimLod::Quarter
        } else {
            AnimLod::PhaseOnly
        }
    }
}

/// The point LOD distances are measured from: the client's camera. Leave it out (a server)
/// and every character evaluates at full rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimLodViewer(pub WorldPos);

impl Resource for AnimLodViewer {}

/// Fixes a character's rate whatever its distance: `Full` for one a game needs exact (a
/// boss, a hit-tested pawn on a listen server), `Quarter` for one it knows is unseen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnimLodPin(pub AnimLod);

impl Component for AnimLodPin {}

/// Ticks `anim.evaluate` has run, for staggering reduced-rate characters across ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnimLodClock(pub u64);

impl Resource for AnimLodClock {}

/// A reduced-rate character's time owed to its graph and the two poses it blends between.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimLodState {
    pub lod: AnimLod,
    /// Seconds since the graph last ran, given to it on its next turn.
    pub pending_dt: f32,
    /// Ticks since the graph last ran.
    pub since: u32,
    /// The previous and the latest evaluated pose; `None` before the first turn.
    pub poses: Option<(Pose, Pose)>,
}

impl Component for AnimLodState {}

impl AnimLodState {
    /// Whether the graph runs this tick: on the character's turn, or at once when it has
    /// nothing to blend yet. Turns are staggered by entity so a crowd spreads over the period.
    pub fn due(&self, entity: Entity, tick: u64) -> bool {
        let period = u64::from(self.lod.period());
        self.poses.is_none() || (tick + u64::from(entity.index())).is_multiple_of(period)
    }

    /// The pose to show: the blend `since + 1` ticks of the way from the previous evaluation
    /// to the latest.
    pub fn shown(&self, out: &mut Pose) {
        if let Some((prev, next)) = &self.poses {
            let t = ((self.since + 1) as f32 / self.lod.period() as f32).min(1.0);
            out.copy_from(prev);
            out.blend_toward(next, t);
        }
    }

    /// Takes a new evaluation: the latest pose becomes the previous one.
    pub fn push(&mut self, evaluated: &Pose, current: &Pose) {
        // A character that has never had a pose starts from this one.
        let prev = match self.poses.take() {
            Some((_, next)) => next,
            None if current.len() == evaluated.len() => current.clone(),
            None => evaluated.clone(),
        };
        self.poses = Some((prev, evaluated.clone()));
        self.since = 0;
        self.pending_dt = 0.0;
    }
}

/// A crowd character's animation without a graph: one looping clip's phase (0..1) and its
/// playback rate. Character rendering samples the clip at the phase.
#[derive(Clone, Debug)]
pub struct PhaseOnly {
    pub clip: Arc<AnimClip>,
    pub phase: f32,
    pub rate: f32,
}

impl Component for PhaseOnly {}

impl PhaseOnly {
    pub fn new(clip: Arc<AnimClip>, phase: f32, rate: f32) -> Self {
        Self { clip, phase, rate }
    }

    /// Advances the phase by `dt` seconds of playback, wrapping.
    pub fn advance(&mut self, dt: f32) {
        let duration = self.clip.duration_s.max(1e-6);
        self.phase = (self.phase + dt * self.rate / duration).rem_euclid(1.0);
    }
}

/// Advances every crowd phase by `dt`; `anim.evaluate` runs it each tick.
pub fn advance_phase_only(crowd: &mut [PhaseOnly], dt: f32) {
    for c in crowd {
        c.advance(dt);
    }
}
