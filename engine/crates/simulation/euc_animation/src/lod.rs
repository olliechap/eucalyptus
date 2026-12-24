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
//! advanced in place each tick. Characters with a graph never go below Quarter. A crowd character
//! with a [`crate::CrowdAnim`] moves between the two forms by distance (ANIM-11, `crowd.rs`).

use std::sync::Arc;

use euc_ecs::{Component, Entity, Resource};
use euc_math::WorldPos;

use crate::math::Fnv;
use crate::{AnimClip, AnimError, Pose, Skeleton};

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
/// playback rate. Character rendering samples the clip at the phase: a crowd renderer reads
/// [`Self::clip_key`] and [`Self::drawn_phase`] from the entity in extract, with no crate edge to
/// animation (ANIM-11). The clip is private so its cached key cannot go stale.
#[derive(Clone, Debug)]
pub struct PhaseOnly {
    clip: Arc<AnimClip>,
    key: u64,
    /// The signed phase step of the last [`Self::advance`], before wrapping; 0 after
    /// [`Self::new`] or [`Self::set_clip`].
    step: f32,
    pub phase: f32,
    pub rate: f32,
    /// The clip it fades out of (ANIM-27), held inline.
    fade: Option<ClipFade>,
}

/// A [`PhaseOnly`]'s outgoing clip while it crossfades (ANIM-27).
#[derive(Clone, Debug)]
struct ClipFade {
    clip: Arc<AnimClip>,
    key: u64,
    phase: f32,
    rate: f32,
    /// The outgoing phase's step at the last advance, as [`PhaseOnly`]'s.
    step: f32,
    elapsed_s: f32,
    time_s: f32,
    /// The outgoing clip's share, 1 at the start and 0 when the time has run.
    weight: f32,
    /// The weight's fall at the last advance.
    weight_step: f32,
}

/// What a frame between ticks draws of a [`PhaseOnly`]'s crossfade (ANIM-27): the outgoing
/// clip's key, its drawn phase, and its drawn share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnClipFade {
    pub clip_key: u64,
    pub phase: f32,
    pub weight: f32,
}

impl Component for PhaseOnly {}

impl PhaseOnly {
    pub fn new(clip: Arc<AnimClip>, phase: f32, rate: f32) -> Self {
        let key = crowd_clip_key(&clip.name, clip.skeleton);
        Self {
            clip,
            key,
            step: 0.0,
            phase,
            rate,
            fade: None,
        }
    }

    /// The clip it plays.
    pub fn clip(&self) -> &Arc<AnimClip> {
        &self.clip
    }

    /// Plays another clip from `phase`, cutting: no crossfade ([`Self::crossfade_to`] fades), and
    /// any fade running is cleared. The drawn step is 0 until the next advance.
    pub fn set_clip(&mut self, clip: Arc<AnimClip>, phase: f32) {
        self.key = crowd_clip_key(&clip.name, clip.skeleton);
        self.clip = clip;
        self.phase = phase;
        self.step = 0.0;
        self.fade = None;
    }

    /// Plays `clip` from `phase`, fading out of the clip it plays over `time_s` seconds
    /// (ANIM-27): the outgoing clip keeps its phase and rate and plays on, and its share falls
    /// linearly from 1 to 0, so a renderer draws the mix ([`Self::drawn_fade`]). `clip` must be
    /// on the same skeleton (not checked, as [`Self::set_clip`]). A `time_s` that is not finite
    /// and above 0 cuts, as `set_clip`.
    ///
    /// Asking for the clip it plays (the same key: name and skeleton) does nothing, whatever the
    /// phase and time, so a caller may ask every tick (ANIM-36); `set_clip` restarts it, or
    /// replaces it by another clip of that name.
    ///
    /// During a fade: back to the outgoing clip reverses it, the two swapping with their phases,
    /// rates and steps and the share becoming `1 − share`, and `phase` is ignored so the drawn mix
    /// does not jump; once the share has reached 0 it is a new fade, from `phase`. To a third clip
    /// drops whichever of the two shows less, and the other fades out from share 1.
    ///
    /// Who calls it is the module spec's Open question on who changes a crowd clip: nothing in the
    /// engine does.
    pub fn crossfade_to(&mut self, clip: Arc<AnimClip>, phase: f32, time_s: f32) {
        let key = crowd_clip_key(&clip.name, clip.skeleton);
        if key == self.key {
            return;
        }
        if !(time_s.is_finite() && time_s > 0.0) {
            self.set_clip(clip, phase);
            return;
        }
        let running = self.fade.as_mut().filter(|f| f.weight > 0.0);
        if let Some(fade) = running.filter(|f| f.key == key) {
            // Back to the outgoing clip: the two swap.
            std::mem::swap(&mut self.clip, &mut fade.clip);
            std::mem::swap(&mut self.key, &mut fade.key);
            std::mem::swap(&mut self.phase, &mut fade.phase);
            std::mem::swap(&mut self.rate, &mut fade.rate);
            std::mem::swap(&mut self.step, &mut fade.step);
            fade.weight = 1.0 - fade.weight;
            fade.weight_step = -fade.weight_step;
            fade.time_s = time_s;
            fade.elapsed_s = time_s * (1.0 - fade.weight);
            return;
        }
        let playing = std::mem::replace(&mut self.clip, clip);
        let playing_key = std::mem::replace(&mut self.key, key);
        // A third clip mid-fade: the outgoing clip goes on fading out if it shows more.
        let outgoing = match self.fade.take() {
            Some(fade) if fade.weight > 0.5 => fade,
            _ => ClipFade {
                clip: playing,
                key: playing_key,
                phase: self.phase,
                rate: self.rate,
                step: self.step,
                elapsed_s: 0.0,
                time_s,
                weight: 1.0,
                weight_step: 0.0,
            },
        };
        self.fade = Some(ClipFade {
            elapsed_s: 0.0,
            time_s,
            weight: 1.0,
            weight_step: 0.0,
            ..outgoing
        });
        self.phase = phase;
        self.step = 0.0;
    }

    /// Advances the phase by `dt` seconds of playback, wrapping, and a crossfade's outgoing
    /// phase and share (ANIM-27): the share is `max(0, 1 − elapsed / time)`, 0 on the tick the
    /// time runs out, and the fade is gone on the tick after.
    pub fn advance(&mut self, dt: f32) {
        let duration = self.clip.duration_s.max(1e-6);
        self.step = dt * self.rate / duration;
        self.phase = (self.phase + self.step).rem_euclid(1.0);
        if self.fade.as_ref().is_some_and(|f| f.weight <= 0.0) {
            self.fade = None;
        }
        if let Some(fade) = &mut self.fade {
            let duration = fade.clip.duration_s.max(1e-6);
            fade.step = dt * fade.rate / duration;
            fade.phase = (fade.phase + fade.step).rem_euclid(1.0);
            fade.elapsed_s += dt;
            let weight = (1.0 - fade.elapsed_s / fade.time_s).max(0.0);
            fade.weight_step = fade.weight - weight;
            fade.weight = weight;
        }
    }

    /// A crossfade runs (ANIM-27).
    pub(crate) fn fading(&self) -> bool {
        self.fade.is_some()
    }

    /// The clip it fades out of (ANIM-27), while a crossfade runs.
    pub fn fade_clip(&self) -> Option<&Arc<AnimClip>> {
        self.fade.as_ref().map(|f| &f.clip)
    }

    /// The outgoing clip's share after the last advance (ANIM-27); 0 with no fade.
    pub fn fade_weight(&self) -> f32 {
        self.fade.as_ref().map_or(0.0, |f| f.weight)
    }

    /// The crossfade between the last tick (`alpha` 0) and this one (`alpha` 1), as
    /// [`Self::drawn_phase`] draws the phase (ANIM-27); `None` with no fade.
    pub fn drawn_fade(&self, alpha: f32) -> Option<DrawnClipFade> {
        let alpha = alpha.clamp(0.0, 1.0);
        self.fade.as_ref().map(|f| DrawnClipFade {
            clip_key: f.key,
            phase: (f.phase - f.step * (1.0 - alpha)).rem_euclid(1.0),
            weight: f.weight + f.weight_step * (1.0 - alpha),
        })
    }

    /// [`crowd_clip_key`] of the clip: what a crowd renderer's cook maps to its atlas row.
    pub fn clip_key(&self) -> u64 {
        self.key
    }

    /// The phase between the last tick (`alpha` 0) and this one (`alpha` 1), the way the clip
    /// played, wrapped to 0..1: what a frame between ticks draws (ANIM-16's rule for poses).
    pub fn drawn_phase(&self, alpha: f32) -> f32 {
        let alpha = alpha.clamp(0.0, 1.0);
        (self.phase - self.step * (1.0 - alpha)).rem_euclid(1.0)
    }

    /// The CPU reference of what an animation texture draws: the clip at `phase × duration`,
    /// with the root held as a graph holds an in-place clip's root.
    pub fn sample_pose(&self, skeleton: &Skeleton, out: &mut Pose) -> Result<(), AnimError> {
        let t = self.phase * self.clip.duration_s;
        self.clip.sample(skeleton, t, out)?;
        self.clip.strip_root(skeleton, t, out);
        Ok(())
    }
}

/// The key a crowd renderer finds a clip's animation-texture rows by: FNV-1a 64 (offset
/// `0xcbf29ce484222325`, prime `0x100000001b3`) over `name` in UTF-8, one `0x00` byte, then
/// `skeleton_hash` as 8 little-endian bytes. A render cook computes it from the `.mclip` header
/// without linking animation.
pub fn crowd_clip_key(name: &str, skeleton_hash: u64) -> u64 {
    let mut h = Fnv::new();
    h.bytes(name.as_bytes());
    h.bytes(&[0]);
    h.bytes(&skeleton_hash.to_le_bytes());
    h.0
}

/// Advances every crowd phase by `dt`. A game with its own crowd store may use it;
/// `anim.evaluate` advances crowd entities itself.
pub fn advance_phase_only(crowd: &mut [PhaseOnly], dt: f32) {
    for c in crowd {
        c.advance(dt);
    }
}
