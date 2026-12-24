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
    /// The clip fading out under it ([`Self::fade_to`]).
    fade: Option<FadingClip>,
    pub phase: f32,
    pub rate: f32,
}

/// The clip a [`PhaseOnly`] is fading out of: it plays on at its own rate while its share falls.
#[derive(Clone, Debug)]
struct FadingClip {
    clip: Arc<AnimClip>,
    key: u64,
    step: f32,
    phase: f32,
    rate: f32,
    /// Its share of the fade's time left, 1 to 0, after the last tick and the one before.
    left: f32,
    last_left: f32,
    /// How much `left` falls a second.
    per_s: f32,
}

/// The clip fading out of a [`PhaseOnly`], as a frame draws it ([`PhaseOnly::drawn_fade`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnFade {
    /// [`crowd_clip_key`] of the clip.
    pub clip_key: u64,
    pub phase: f32,
    /// Its weight, above 0 and at most 1; [`PhaseOnly::clip`] has the rest.
    pub weight: f32,
}

/// A fade's weight from the time it has left: smooth at both ends, and `ease(1 - t)` is
/// `1 - ease(t)`, so a fade turned round goes back the way it came.
fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// `step` for `dt` seconds of `clip` at `rate`.
fn phase_step(clip: &AnimClip, rate: f32, dt: f32) -> f32 {
    dt * rate / clip.duration_s.max(1e-6)
}

impl Component for PhaseOnly {}

impl PhaseOnly {
    pub fn new(clip: Arc<AnimClip>, phase: f32, rate: f32) -> Self {
        let key = crowd_clip_key(&clip.name, clip.skeleton);
        Self {
            clip,
            key,
            step: 0.0,
            fade: None,
            phase,
            rate,
        }
    }

    /// The clip it plays.
    pub fn clip(&self) -> &Arc<AnimClip> {
        &self.clip
    }

    /// Plays another clip from `phase`, cutting; [`Self::fade_to`] blends. The drawn step is 0
    /// until the next advance.
    pub fn set_clip(&mut self, clip: Arc<AnimClip>, phase: f32) {
        self.key = crowd_clip_key(&clip.name, clip.skeleton);
        self.clip = clip;
        self.phase = phase;
        self.step = 0.0;
        self.fade = None;
    }

    /// Plays another clip from `phase`, blending out of the one playing over `seconds`
    /// (ANIM-27). The old clip plays on at the rate it had; set [`Self::rate`] after this call
    /// for the new one's. A time that is not above 0 cuts, as [`Self::set_clip`] does.
    ///
    /// - The clip already playing: nothing changes, so a game may ask every tick.
    /// - The clip fading out: the fade turns round from where it is, at that clip's own phase and
    ///   rate; `phase` is not used.
    /// - A third clip in the middle of a fade: it fades out of whichever of the two shows more,
    ///   and the other is dropped at once: a jump of at most half the way between their poses, in
    ///   the middle of the fade, and less towards its ends.
    pub fn fade_to(&mut self, clip: Arc<AnimClip>, phase: f32, seconds: f32) {
        if !(seconds.is_finite() && seconds > 0.0) {
            self.set_clip(clip, phase);
            return;
        }
        let key = crowd_clip_key(&clip.name, clip.skeleton);
        if key == self.key {
            return;
        }
        let per_s = seconds.recip();
        let (mut left, mut last_left) = (1.0, 1.0);
        let old = self.fade.take();
        let (next_phase, next_step, next_rate) = match &old {
            // One that ended last tick is only kept for the frames before that tick.
            Some(f) if f.key == key && f.left > 0.0 => {
                (left, last_left) = (1.0 - f.left, 1.0 - f.last_left);
                (f.phase, f.step, f.rate)
            }
            _ => (phase, 0.0, self.rate),
        };
        self.fade = Some(match old {
            Some(f) if f.key != key && f.left > 0.5 => FadingClip {
                left,
                last_left,
                per_s,
                ..f
            },
            _ => FadingClip {
                clip: Arc::clone(&self.clip),
                key: self.key,
                step: self.step,
                phase: self.phase,
                rate: self.rate,
                left,
                last_left,
                per_s,
            },
        });
        (self.clip, self.key) = (clip, key);
        (self.phase, self.step, self.rate) = (next_phase, next_step, next_rate);
    }

    /// Whether a clip is still fading out ([`Self::fade_to`]).
    pub fn is_fading(&self) -> bool {
        self.fade.as_ref().is_some_and(|f| f.left > 0.0)
    }

    /// Advances the phase by `dt` seconds of playback, wrapping, and a fade with it.
    pub fn advance(&mut self, dt: f32) {
        self.step = phase_step(&self.clip, self.rate, dt);
        self.phase = (self.phase + self.step).rem_euclid(1.0);
        // A fade that ended last tick was still drawn between that tick and the one before.
        self.fade = self.fade.take().filter(|f| f.left > 0.0);
        if let Some(f) = &mut self.fade {
            f.step = phase_step(&f.clip, f.rate, dt);
            f.phase = (f.phase + f.step).rem_euclid(1.0);
            f.last_left = f.left;
            let left = (f.left - dt * f.per_s).clamp(0.0, 1.0);
            // Rounding must not cost the fade one more tick.
            f.left = if left < 1e-5 { 0.0 } else { left };
        }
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

    /// The clip fading out ([`Self::fade_to`]) as a frame between the last tick (`alpha` 0) and
    /// this one (`alpha` 1) draws it, or `None` when only [`Self::clip`] shows.
    pub fn drawn_fade(&self, alpha: f32) -> Option<DrawnFade> {
        let f = self.fade.as_ref()?;
        let back = 1.0 - alpha.clamp(0.0, 1.0);
        let weight = ease(f.left + (f.last_left - f.left) * back);
        (weight > 0.0).then(|| DrawnFade {
            clip_key: f.key,
            phase: (f.phase - f.step * back).rem_euclid(1.0),
            weight,
        })
    }

    /// The CPU reference of what an animation texture draws after the last tick: the clip at
    /// `phase × duration`, with the root held as a graph holds an in-place clip's root, blended
    /// toward the clip fading out by its weight.
    pub fn sample_pose(&self, skeleton: &Skeleton, out: &mut Pose) -> Result<(), AnimError> {
        sample_in_place(&self.clip, self.phase, skeleton, out)?;
        if let (Some(f), Some(drawn)) = (&self.fade, self.drawn_fade(1.0)) {
            let mut old = Pose::default();
            sample_in_place(&f.clip, f.phase, skeleton, &mut old)?;
            out.blend_toward(&old, drawn.weight);
        }
        Ok(())
    }
}

/// `clip` at `phase`, with its root held.
fn sample_in_place(
    clip: &AnimClip,
    phase: f32,
    skeleton: &Skeleton,
    out: &mut Pose,
) -> Result<(), AnimError> {
    let t = phase * clip.duration_s;
    clip.sample(skeleton, t, out)?;
    clip.strip_root(skeleton, t, out);
    Ok(())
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
