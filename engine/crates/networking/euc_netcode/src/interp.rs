//! Interpolation of remote entities (NETC-05).
//!
//! A remote entity (one the client does not predict) is drawn in the past, at
//! `render time = estimated server time − interp delay`, between the two received states that
//! bracket it. The simulation keeps the newest server state (the proxy's `WorldTransform` is
//! there), and the interpolated pose is drawn through physics' [`VisualOffset`]: the offset from
//! the simulated pose to the sampled one, composed with any [`NetVisualOffset`] left from
//! prediction.
//!
//! - [`Interpolated`]: how a component blends between two states and runs on past the newest.
//! - [`InterpolationBuffer`]: per entity and component, a ring of the last
//!   [`INTERPOLATION_STATES`] states with their server tick and arrival time. The prediction sink
//!   pushes every state replication applies to an entity the client does not predict, changed or
//!   not. In delta mode replication sends an entity only when it changed, so a still entity's
//!   buffer stops advancing and it is held at its newest state.
//! - [`InterpolationClock`]: a world resource, one per client. Render time advances on the
//!   render clock (real frame time), never on the dilated tick clock; the server time it is
//!   measured against comes from each newest server tick's arrival on that clock. The delay
//!   adapts between `netcode.interp_delay_min_ms` and `max_ms`: 1.5 send intervals plus twice
//!   the arrival jitter, growing to the ceiling within 100 ms while the buffers starve and
//!   shrinking by 2 ms a second when they are healthy.
//!
//! Past an entity's newest state it is extrapolated, capped at `netcode.extrapolate_cap_ms.pawn`.
//! That alone is not starvation: the server sends an entity only when it changed, so a still
//! entity's newest state stays where it is while newer snapshots arrive. A frame starves when
//! render time runs past the newest server tick heard at all, and counts once some entity has
//! had two states bracket render time (before that, each entity is drawn at its oldest state).

use std::collections::VecDeque;
use std::marker::PhantomData;

use euc_ecs::{Component, Entity, QueryState, Resource, With, Without, World};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{Collider, VisualOffset, WorldTransform};
use euc_replication::Replicated;

use crate::smooth::{compose, NetVisualOffset, NoVisualSmoothing, SmoothingConfig};
use crate::spawn::Unspawned;
use crate::Predicted;

/// States each [`InterpolationBuffer`] keeps.
pub const INTERPOLATION_STATES: usize = 8;

/// The most states a multiplied type's buffer holds (NETC-46): [`INTERPOLATION_STATES`] ×
/// [`MAX_DELAY_MULTIPLIER`].
pub const MAX_INTERPOLATION_STATES: usize = 32;

/// How many states a type drawn `delay × multiplier` behind keeps (NETC-46):
/// [`INTERPOLATION_STATES`] × ⌈multiplier⌉, at most [`MAX_INTERPOLATION_STATES`], so the
/// multiplied delay spans as many states as the plain delay does in a plain buffer.
pub fn buffer_states(multiplier: f32) -> usize {
    let m = if multiplier.is_finite() {
        multiplier.ceil().clamp(1.0, MAX_DELAY_MULTIPLIER) as usize
    } else {
        1
    };
    (INTERPOLATION_STATES * m).min(MAX_INTERPOLATION_STATES)
}

/// A replicated component remote entities are drawn with, between received states.
///
/// `#[derive(Interpolated)]` writes it field by field (NETC-17); by hand, use [`hermite`] for a
/// position with its velocity, [`lerp_angle`] for an angle, and the earlier state's value for
/// discrete fields (a step at the later state's tick).
pub trait Interpolated: Replicated + Clone {
    /// The state `t` (0..1) of the way from `a` to `b`, which are `dt_s` seconds apart.
    fn interpolate(a: &Self, b: &Self, t: f32, dt_s: f32) -> Self;
    /// `last`, run on `dt_s` seconds past its tick (dead reckoning).
    fn extrapolate(last: &Self, dt_s: f32) -> Self;
    /// The entity's pose in this state (the same pose its `WorldTransform` takes from the
    /// newest state), or `None` when the component does not carry the pose.
    fn pose(&self) -> Option<(WorldPos, Quat)> {
        None
    }
}

/// Cubic Hermite between `p0` (velocity `v0`) and `p1` (velocity `v1`), `dt_s` seconds apart.
pub fn hermite(p0: f32, v0: f32, p1: f32, v1: f32, t: f32, dt_s: f32) -> f32 {
    let (t2, t3) = (t * t, t * t * t);
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    h00 * p0 + h10 * dt_s * v0 + h01 * p1 + h11 * dt_s * v1
}

/// The angle `t` of the way from `a` to `b` (radians) the short way round, in `-π..=π`.
pub fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let d = (b - a + PI).rem_euclid(TAU) - PI;
    (a + d * t + PI).rem_euclid(TAU) - PI
}

/// A remote entity's interpolated value of `T` at render time, for a component that does not
/// carry the entity's pose (animation state, a door's open fraction kept apart from its hinge):
/// presentation reads it, while the simulation keeps the newest server value in `T` (NETC-17).
/// The sampler writes it every frame for each remote entity with a buffer of `T`; an entity the
/// client starts to predict loses it with the buffer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn<T>(pub T);

impl<T: Send + Sync + 'static> Component for Drawn<T> {}

/// What presentation draws of `T` on `e`: its [`Drawn<T>`] when the sampler wrote one (a remote
/// entity's value at render time), else its `T` (an entity the client predicts, or one not yet
/// sampled). `None` when it has neither.
pub fn drawn_or<T: Interpolated>(world: &World, e: Entity) -> Option<&T> {
    world
        .get::<Drawn<T>>(e)
        .map(|d| &d.0)
        .or_else(|| world.get::<T>(e))
}

/// The pose a type with `#[interpolated(pose)]` draws its entity at (NETC-17), as
/// [`crate::PredictedPose`] is for `#[predicted(pose)]`.
pub trait InterpolatedPose {
    fn interpolated_pose(&self) -> (WorldPos, Quat);
}

/// A value `#[derive(Interpolated)]` blends linearly (slerps, for a rotation) between two
/// states (NETC-17). Implemented for the float, vector, position and rotation types the derive
/// recognises; a field of another type that implements it takes `#[interpolate(linear)]`.
pub trait Blend {
    /// The value `t` (0..1) of the way from `a` to `b`.
    fn blend(a: &Self, b: &Self, t: f32) -> Self;
}

impl Blend for f32 {
    fn blend(a: &Self, b: &Self, t: f32) -> Self {
        a + (b - a) * t
    }
}

impl Blend for f64 {
    fn blend(a: &Self, b: &Self, t: f32) -> Self {
        a + (b - a) * f64::from(t)
    }
}

impl Blend for Vec3 {
    fn blend(a: &Self, b: &Self, t: f32) -> Self {
        a.lerp(*b, t)
    }
}

impl Blend for DVec3 {
    fn blend(a: &Self, b: &Self, t: f32) -> Self {
        let t = f64::from(t);
        DVec3::new(
            a.x + (b.x - a.x) * t,
            a.y + (b.y - a.y) * t,
            a.z + (b.z - a.z) * t,
        )
    }
}

impl Blend for WorldPos {
    fn blend(a: &Self, b: &Self, t: f32) -> Self {
        WorldPos(DVec3::blend(&a.0, &b.0, t))
    }
}

impl Blend for Quat {
    /// The shortest arc.
    fn blend(a: &Self, b: &Self, t: f32) -> Self {
        a.slerp(*b, t)
    }
}

/// The phase `t` of the way from `a` to `b` on a ring of `wrap` steps (`0..wrap`), the short way
/// round, rounded to a step: `lerp_angle` on integers (an animation state's `u16` phase).
pub fn lerp_phase(a: u64, b: u64, wrap: u64, t: f32) -> u64 {
    let wrap = wrap.max(1) as i128;
    let (a, b) = (i128::from(a) % wrap, i128::from(b) % wrap);
    let mut d = (b - a).rem_euclid(wrap);
    if d * 2 > wrap {
        d -= wrap;
    }
    let step = (d as f64 * f64::from(t)).round() as i128;
    (a + step).rem_euclid(wrap) as u64
}

/// What [`InterpolationBuffer::sample`] gives.
#[derive(Clone, Debug, PartialEq)]
pub enum Sampled<T> {
    /// Between two states, or held at the oldest state before render time reaches it.
    Interpolated(T),
    /// Past the newest state by `age_s` seconds, run on by at most the cap.
    Extrapolated { value: T, age_s: f32 },
}

impl<T> Sampled<T> {
    pub fn value(&self) -> &T {
        match self {
            Self::Interpolated(v) | Self::Extrapolated { value: v, .. } => v,
        }
    }
}

/// One remote entity's received states of `T`, oldest first.
#[derive(Clone, Debug)]
pub struct InterpolationBuffer<T> {
    /// `(server tick, arrival on the render clock in seconds, state)`, ticks ascending.
    states: VecDeque<(u64, f64, T)>,
    /// The most states it keeps: [`INTERPOLATION_STATES`], or more for a multiplied type.
    capacity: usize,
    tick_s: f64,
    /// Two states have bracketed render time: from now on, running past the newest is
    /// starvation.
    pub(crate) primed: bool,
    /// The pose the sampler last drew the entity at.
    pub(crate) drawn: Option<(WorldPos, Quat)>,
    /// The last frame's sampled pose, blend included, whether it ran on past the newest state,
    /// and the newest tick it had (NETC-46).
    last: Option<LastSample>,
    /// The extrapolation error being blended out since data resumed (NETC-46).
    blend: Option<ExtrapolationBlend>,
    /// The entity's collider shape, built once for its extrapolation sweeps (NETC-46); `None`
    /// until its first run-on.
    sweep: Option<(euc_physics::ShapeRef, euc_physics::SweepShape)>,
    /// Its type's delay multiplier was refused for it, its collider hit-relevant: counted once,
    /// and gone with the buffer (NETC-46).
    multiplier_refused: bool,
    /// The entity's [`NetTeleport`](crate::NetTeleport) stamp as last read; the first is a
    /// baseline (NETC-26).
    teleport_stamp: Option<crate::NetTeleport>,
    /// The server tick of the newest teleport: no sample blends across it. States before it are
    /// drawn until render time reaches it, and states from it after (NETC-26).
    cut: Option<u64>,
    /// A cut noted and not yet drawn: the first draw from the states at or after it is the frame
    /// the entity's drawn discontinuity count moves on (ruling A11).
    cut_pending: bool,
}

/// At most this many extrapolation sweeps a frame, over every interpolated type (NETC-46): an
/// entity past it holds its newest state, counted.
pub const MAX_EXTRAPOLATION_SWEEPS: u32 = 32;

/// A run-on stops this far short of static geometry it would pass into (NETC-46).
const SWEEP_STOP_M: f32 = 0.02;

/// Data resumes after extrapolation: the error between where the entity ran on to and where the
/// new data puts it is blended out over this long (NETC-46).
pub const EXTRAPOLATION_BLEND_S: f64 = 0.15;

#[derive(Clone, Copy, Debug, PartialEq)]
struct LastSample {
    pose: (WorldPos, Quat),
    ran_on: bool,
    newest: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ExtrapolationBlend {
    translation: Vec3,
    rotation: Quat,
    from_tick: f64,
}

impl<T: Send + Sync + 'static> Component for InterpolationBuffer<T> {}

impl<T: Interpolated> InterpolationBuffer<T> {
    /// An empty buffer of [`INTERPOLATION_STATES`] for a server ticking at `tick_hz`.
    pub fn new(tick_hz: u32) -> Self {
        Self::with_states(tick_hz, INTERPOLATION_STATES)
    }

    /// An empty buffer of `states` (1 to [`MAX_INTERPOLATION_STATES`]), allocated once here:
    /// pushing never allocates.
    pub fn with_states(tick_hz: u32, states: usize) -> Self {
        let capacity = states.clamp(1, MAX_INTERPOLATION_STATES);
        Self {
            states: VecDeque::with_capacity(capacity),
            capacity,
            tick_s: 1.0 / f64::from(tick_hz.max(1)),
            primed: false,
            drawn: None,
            last: None,
            blend: None,
            sweep: None,
            multiplier_refused: false,
            teleport_stamp: None,
            cut: None,
            cut_pending: false,
        }
    }

    /// Reads the entity's teleport stamp (NETC-26): when it changed since the last read (its
    /// `seq` or its `tick`: the whole stamp, ruling A3), the stamp's tick becomes the buffer's
    /// cut, any extrapolation blend is dropped, and it returns true. The first stamp read is a
    /// baseline.
    pub fn note_teleport(&mut self, stamp: &crate::NetTeleport) -> bool {
        let changed = self.teleport_stamp.is_some_and(|seen| seen != *stamp);
        self.teleport_stamp = Some(*stamp);
        if changed {
            let newest = self.newest_tick().unwrap_or(0);
            self.cut = Some(stamp.tick_at_or_before(newest));
            self.cut_pending = true;
            self.blend = None;
            self.last = None;
        }
        changed
    }

    /// Whether a draw at `server_tick` is the first from the states at or after the noted cut
    /// (NETC-26, ruling A11): true once a cut, on the frame the drawn pose crosses it. The
    /// sampler moves the entity's drawn discontinuity count then, not when the stamp arrives,
    /// which is a delay earlier, so a rig, the motion vectors and animation cut on the frame
    /// that draws the jump.
    fn take_cut_drawn(&mut self, server_tick: f64) -> bool {
        let Some(cut) = self.cut.filter(|_| self.cut_pending) else {
            return false;
        };
        let crossed = server_tick >= cut as f64 || self.oldest_tick().is_some_and(|o| o >= cut);
        if crossed {
            self.cut_pending = false;
        }
        crossed
    }

    /// The server tick of the newest teleport the buffer cuts at, if any (NETC-26).
    pub fn cut_tick(&self) -> Option<u64> {
        self.cut
    }

    /// The states a sample at `server_tick` may use, as `lo..hi`, and whether a teleport ends
    /// them (`hi` is the cut): with a cut inside the buffer, the states before it until render
    /// time reaches it, and the states from it after.
    fn sample_range(&self, server_tick: f64) -> (usize, usize, bool) {
        let len = self.states.len();
        let Some(cut) = self.cut else {
            return (0, len, false);
        };
        let k = self.states.partition_point(|s| s.0 < cut);
        if k == 0 || k == len {
            // Every state is on one side of it.
            (0, len, false)
        } else if server_tick < cut as f64 {
            (0, k, true)
        } else {
            (k, len, false)
        }
    }

    /// Adds the state for `tick`, which arrived at `arrival_s`. A state for a tick it holds
    /// replaces it; one out of order goes in its place; one older than every state of a full
    /// buffer is dropped. Never allocates.
    pub fn push(&mut self, tick: u64, arrival_s: f64, value: T) {
        let at = self.states.partition_point(|s| s.0 < tick);
        if let Some(s) = self.states.get_mut(at)
            && s.0 == tick
        {
            *s = (tick, arrival_s, value);
            return;
        }
        if self.states.len() == self.capacity {
            if at == 0 {
                return;
            }
            self.states.pop_front();
            self.states.insert(at - 1, (tick, arrival_s, value));
        } else {
            self.states.insert(at, (tick, arrival_s, value));
        }
    }

    pub fn len(&self) -> usize {
        self.states.len()
    }

    /// The most states it keeps.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    pub fn newest_tick(&self) -> Option<u64> {
        self.states.back().map(|s| s.0)
    }

    pub fn oldest_tick(&self) -> Option<u64> {
        self.states.front().map(|s| s.0)
    }

    /// Whether an extrapolation error is still being blended out (NETC-46): the entity is drawn
    /// off its sampled pose by what is left of it.
    pub fn is_blending_out(&self) -> bool {
        self.blend.is_some()
    }

    /// The newest state.
    pub fn newest(&self) -> Option<&T> {
        self.states.back().map(|s| &s.2)
    }

    /// The newest state's arrival on the render clock.
    pub fn newest_arrival_s(&self) -> Option<f64> {
        self.states.back().map(|s| s.1)
    }

    /// The state at fractional server tick `server_tick`. Before the oldest state it holds the
    /// oldest; past the newest it extrapolates, by at most `cap_s`.
    ///
    /// Never blends across a teleport (NETC-26): before its tick the states before it are drawn,
    /// held at the last of them rather than run on; from its tick, the states after it.
    pub fn sample(&self, server_tick: f64, cap_s: f32) -> Option<Sampled<T>> {
        let (lo, hi, before_cut) = self.sample_range(server_tick);
        let (first, last) = (self.states.get(lo)?, self.states.get(hi.checked_sub(1)?)?);
        if server_tick <= first.0 as f64 {
            return Some(Sampled::Interpolated(first.2.clone()));
        }
        if before_cut && server_tick >= last.0 as f64 {
            return Some(Sampled::Interpolated(last.2.clone()));
        }
        if server_tick >= last.0 as f64 {
            let age_s = ((server_tick - last.0 as f64) * self.tick_s) as f32;
            if age_s <= 0.0 {
                return Some(Sampled::Interpolated(last.2.clone()));
            }
            return Some(Sampled::Extrapolated {
                value: T::extrapolate(&last.2, age_s.min(cap_s.max(0.0))),
                age_s,
            });
        }
        // first.0 < server_tick < last.0, so a bracketing pair exists in `lo..hi`.
        let b = lo
            + self
                .states
                .range(lo..hi)
                .take_while(|s| (s.0 as f64) <= server_tick)
                .count();
        let (a, b) = (&self.states[b - 1], &self.states[b]);
        let span = (b.0 - a.0) as f64;
        let t = ((server_tick - a.0 as f64) / span) as f32;
        Some(Sampled::Interpolated(T::interpolate(
            &a.2,
            &b.2,
            t,
            (span * self.tick_s) as f32,
        )))
    }

    /// `pose` sampled at `render_tick`, with what is left of an extrapolation error blended
    /// out on top (NETC-46). Read-only: for a press view.
    pub(crate) fn blended_at(&self, render_tick: f64, pose: (WorldPos, Quat)) -> (WorldPos, Quat) {
        let Some(b) = self.blend else {
            return pose;
        };
        let span = EXTRAPOLATION_BLEND_S / self.tick_s;
        let left = (1.0 - (render_tick - b.from_tick) / span).clamp(0.0, 1.0) as f32;
        if left <= 0.0 {
            return pose;
        }
        let t = b.translation * left;
        (
            WorldPos(DVec3::new(
                pose.0 .0.x + f64::from(t.x),
                pose.0 .0.y + f64::from(t.y),
                pose.0 .0.z + f64::from(t.z),
            )),
            compose(Quat::IDENTITY.slerp(b.rotation, left), pose.1),
        )
    }

    /// Draws `pose`, sampled at `render_tick` (`ran_on` past the newest state), blending out
    /// the error when new data arrives after the entity ran on (NETC-46): the gap between the
    /// last frame's pose and this one becomes an offset that falls to nothing over
    /// [`EXTRAPOLATION_BLEND_S`]. Returns the pose to draw and whether a blend began.
    pub(crate) fn blend_pose(
        &mut self,
        render_tick: f64,
        pose: (WorldPos, Quat),
        ran_on: bool,
    ) -> ((WorldPos, Quat), bool) {
        let newest = self.newest_tick().unwrap_or(0);
        let mut began = false;
        if let Some(last) = self.last
            && last.ran_on
            && newest > last.newest
        {
            self.blend = Some(ExtrapolationBlend {
                translation: delta(last.pose.0, pose.0),
                rotation: compose(last.pose.1, pose.1.inverse()),
                from_tick: render_tick,
            });
            began = true;
        }
        let shown = self.blended_at(render_tick, pose);
        if shown == pose {
            self.blend = None;
        }
        self.last = Some(LastSample {
            pose: shown,
            ran_on,
            newest,
        });
        (shown, began)
    }

    /// Whether render time `server_tick` has run past the newest state.
    pub fn starved(&self, server_tick: f64) -> bool {
        self.states
            .back()
            .is_some_and(|s| (s.0 as f64) < server_tick)
    }

    /// Whether two states bracket `server_tick`.
    pub fn brackets(&self, server_tick: f64) -> bool {
        match (self.states.front(), self.states.back()) {
            (Some(a), Some(b)) => {
                a.0 != b.0 && (a.0 as f64) <= server_tick && server_tick <= b.0 as f64
            }
            _ => false,
        }
    }
}

/// The resolved interpolation settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InterpolationConfig {
    /// The server's tick rate (`netcode.tick_hz`).
    pub tick_hz: u32,
    /// `netcode.interp_delay_min_ms`.
    pub delay_min_ms: f32,
    /// `netcode.interp_delay_max_ms`.
    pub delay_max_ms: f32,
    /// `netcode.extrapolate_cap_ms.pawn`: how far past the newest state an entity of
    /// [`InterpClass::Pawn`] runs on.
    pub extrapolate_cap_ms: f32,
    /// `netcode.extrapolate_cap_ms.vehicle`: the same for [`InterpClass::Vehicle`] (NETC-46).
    pub extrapolate_cap_vehicle_ms: f32,
}

/// Which extrapolation cap an interpolated type runs on past its newest state (NETC-46): a
/// character's (`netcode.extrapolate_cap_ms.pawn`, the default) or a vehicle's or aircraft's
/// (`netcode.extrapolate_cap_ms.vehicle`). Set by `crate::Prediction::interpolation_class`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum InterpClass {
    #[default]
    Pawn,
    Vehicle,
}

/// The largest delay multiplier an interpolated type may have (NETC-46).
pub const MAX_DELAY_MULTIPLIER: f32 = 4.0;

/// An interpolated type's options (NETC-46), set by
/// [`crate::Prediction::interpolation_options`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InterpOptions {
    pub class: InterpClass,
    /// Drawn `delay × delay_multiplier` behind the server: 1 to [`MAX_DELAY_MULTIPLIER`].
    pub delay_multiplier: f32,
}

impl Default for InterpOptions {
    fn default() -> Self {
        Self {
            class: InterpClass::Pawn,
            delay_multiplier: 1.0,
        }
    }
}

/// Each class's extrapolation cap, in seconds, for one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ExtrapolationCaps {
    pub pawn_s: f32,
    pub vehicle_s: f32,
}

impl ExtrapolationCaps {
    pub fn for_class(&self, class: InterpClass) -> f32 {
        match class {
            InterpClass::Pawn => self.pawn_s,
            InterpClass::Vehicle => self.vehicle_s,
        }
    }
}

impl Default for InterpolationConfig {
    fn default() -> Self {
        Self {
            tick_hz: 60,
            delay_min_ms: 16.0,
            delay_max_ms: 100.0,
            extrapolate_cap_ms: 100.0,
            extrapolate_cap_vehicle_ms: 250.0,
        }
    }
}

/// Totals since the clock was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InterpolationStats {
    /// Frames with at least one entity that has bracketed render time.
    pub frames: u64,
    /// Of those, frames where render time ran past the newest server tick heard.
    pub starved_frames: u64,
    /// Entity samples drawn.
    pub samples: u64,
    /// Of those, samples run on past the entity's newest state by its velocity.
    pub extrapolated: u64,
    /// Of those, samples past the entity's newest state that it held: a still entity, which
    /// replication stops sending until it changes.
    pub held: u64,
    /// Of those, samples past the newest state by more than the cap: held at the cap.
    pub capped: u64,
    /// Times data resumed after an entity ran on and the error began to blend out (NETC-46).
    pub blend_outs: u64,
    /// Entities of a type with a delay multiplier drawn at 1 because their collider is
    /// hit-relevant, each once (NETC-46).
    pub multiplier_refused: u64,
    /// Draws of a multiplied type whose full buffer's oldest state is newer than its multiplied
    /// render time: held at the oldest state (NETC-46). Never silent.
    pub multiplier_clamped: u64,
    /// Live `netcode.interp_delay_max_ms` changes held down to the ceiling every multiplied
    /// type's buffer and the client's history fit (NETC-46).
    pub delay_max_clamped: u64,
    /// Server states buffers started from when their entity left prediction (NETC-46).
    pub seeded_states: u64,
    /// Extrapolation sweeps cast against static geometry (NETC-46).
    pub sweeps: u64,
    /// Of those, run-ons stopped short of static geometry.
    pub blocked: u64,
    /// Run-ons past a frame's [`MAX_EXTRAPOLATION_SWEEPS`], held at the newest state.
    pub sweeps_over_budget: u64,
}

impl InterpolationStats {
    /// `starved_frames / frames`, 0 before any frame counted.
    pub fn starved_fraction(&self) -> f64 {
        if self.frames == 0 {
            0.0
        } else {
            self.starved_frames as f64 / self.frames as f64
        }
    }
}

/// One frame of samples, summed over every interpolated type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SampleFrame {
    pub primed: bool,
    pub starved: bool,
    pub samples: u64,
    pub extrapolated: u64,
    pub held: u64,
    pub capped: u64,
    pub blend_outs: u64,
    pub multiplier_refused: u64,
    pub multiplier_clamped: u64,
    pub sweeps: u32,
    pub blocked: u64,
    pub sweeps_over_budget: u64,
}

/// Arrival smoothing: the server-time offset follows each sample by this much.
const OFFSET_GAIN: f64 = 0.05;
/// The jitter and send-interval averages follow each sample by this much.
const JITTER_GAIN: f64 = 0.1;
/// A server time this far off the estimate (a pause, a reconnect) restarts the estimate.
const RESET_S: f64 = 1.0;
/// The delay reaches its ceiling within this long of starving.
const GROW_S: f64 = 0.1;
/// The delay shrinks toward its target by this much a second when the buffers are healthy.
const SHRINK_S_PER_S: f64 = 0.002;

/// The client's interpolation time: a world resource the client plugin keeps, which games read
/// for the time remote entities are drawn at (a hit claim's view time, NETC-06).
#[derive(Clone, Debug)]
pub struct InterpolationClock {
    config: InterpolationConfig,
    tick_s: f64,
    /// The render clock: real frame time since the clock was made.
    now_s: f64,
    /// The newest server tick heard.
    newest: Option<u64>,
    /// Server time minus render time at a state's arrival, averaged.
    offset_s: f64,
    /// Mean absolute deviation of arrivals from the offset.
    jitter_s: f64,
    /// Average server time between newest ticks heard.
    interval_s: f64,
    delay_s: f64,
    render_tick: Option<f64>,
    /// The last frame starved.
    starving: bool,
    stats: InterpolationStats,
    /// Each multiplied type's buffer size (NETC-46); every other type keeps
    /// [`INTERPOLATION_STATES`].
    buffer_states: Vec<(&'static str, usize)>,
}

impl Resource for InterpolationClock {}

impl InterpolationClock {
    pub fn new(config: InterpolationConfig) -> Self {
        let tick_s = 1.0 / f64::from(config.tick_hz.max(1));
        Self {
            config,
            tick_s,
            now_s: 0.0,
            newest: None,
            offset_s: 0.0,
            jitter_s: 0.0,
            interval_s: tick_s,
            delay_s: f64::from(config.delay_min_ms) / 1000.0,
            render_tick: None,
            starving: false,
            stats: InterpolationStats::default(),
            buffer_states: Vec::new(),
        }
    }

    /// The buffer size of each type with more than [`INTERPOLATION_STATES`] (NETC-46).
    pub(crate) fn set_buffer_states(&mut self, sizes: Vec<(&'static str, usize)>) {
        self.buffer_states = sizes;
    }

    /// How many states a buffer of type `name` keeps.
    pub fn buffer_states_of(&self, name: &str) -> usize {
        self.buffer_states
            .iter()
            .find(|s| s.0 == name)
            .map_or(INTERPOLATION_STATES, |s| s.1)
    }

    /// Counts a live delay ceiling held down to what the buffers and history fit (NETC-46).
    pub(crate) fn note_delay_clamped(&mut self) {
        self.stats.delay_max_clamped += 1;
    }

    pub fn config(&self) -> &InterpolationConfig {
        &self.config
    }

    /// The render clock, in seconds.
    pub fn now_s(&self) -> f64 {
        self.now_s
    }

    /// Moves the render clock on by a frame's real time. Once a frame, before its states arrive.
    pub fn tick_render(&mut self, frame_dt_s: f64) {
        if frame_dt_s.is_finite() && frame_dt_s > 0.0 {
            self.now_s += frame_dt_s;
        }
    }

    /// The newest server tick heard now; ticks at or below the newest so far are ignored.
    pub fn on_server_tick(&mut self, tick: u64) {
        let sample = tick as f64 * self.tick_s - self.now_s;
        match self.newest {
            Some(newest) if tick <= newest => return,
            Some(newest) if (sample - self.offset_s).abs() < RESET_S => {
                let gap = (tick - newest) as f64 * self.tick_s;
                self.interval_s += JITTER_GAIN * (gap - self.interval_s);
                let dev = sample - self.offset_s;
                self.offset_s += OFFSET_GAIN * dev;
                self.jitter_s += JITTER_GAIN * (dev.abs() - self.jitter_s);
            }
            _ => {
                self.offset_s = sample;
                self.jitter_s = 0.0;
                self.interval_s = self.tick_s;
                self.render_tick = None;
                self.delay_s = self.target_s();
            }
        }
        self.newest = Some(tick);
    }

    /// The delay the clock steers toward: 1.5 send intervals plus twice the jitter's standard
    /// deviation (1.25 mean absolute deviations), within the bounds.
    fn target_s(&self) -> f64 {
        let (lo, hi) = self.bounds_s();
        (1.5 * self.interval_s + 2.0 * 1.25 * self.jitter_s).clamp(lo, hi)
    }

    fn bounds_s(&self) -> (f64, f64) {
        let lo = f64::from(self.config.delay_min_ms.max(0.0)) / 1000.0;
        let hi = f64::from(self.config.delay_max_ms) / 1000.0;
        (lo, hi.max(lo))
    }

    /// Steps the delay by a frame and works out the frame's render time. Render time never goes
    /// back: a delay that grows holds it until the newest states catch up.
    pub fn advance(&mut self, frame_dt_s: f64) {
        if self.newest.is_none() {
            return;
        }
        let dt = if frame_dt_s.is_finite() {
            frame_dt_s.max(0.0)
        } else {
            0.0
        };
        let (lo, hi) = self.bounds_s();
        let target = self.target_s();
        let grow = (hi - lo) / GROW_S * dt;
        if self.starving {
            self.delay_s = (self.delay_s + grow).min(hi);
        } else if self.delay_s < target {
            self.delay_s = (self.delay_s + grow).min(target);
        } else {
            self.delay_s = (self.delay_s - SHRINK_S_PER_S * dt).max(target);
        }
        let render = (self.now_s + self.offset_s - self.delay_s) / self.tick_s;
        self.render_tick = Some(self.render_tick.map_or(render, |prev| prev.max(render)));
    }

    /// The newest server tick heard.
    pub fn newest_tick(&self) -> Option<u64> {
        self.newest
    }

    /// Whether render time has run past the newest server tick heard.
    pub fn starved(&self) -> bool {
        match (self.render_tick, self.newest) {
            (Some(r), Some(n)) => r > n as f64,
            _ => false,
        }
    }

    /// The fractional server tick remote entities are drawn at this frame.
    pub fn render_tick(&self) -> Option<f64> {
        self.render_tick
    }

    /// The delay in server ticks.
    pub fn delay_ticks(&self) -> f64 {
        self.delay_s / self.tick_s
    }

    pub fn delay_ms(&self) -> f32 {
        (self.delay_s * 1000.0) as f32
    }

    pub fn jitter_ms(&self) -> f32 {
        (self.jitter_s * 1.25 * 1000.0) as f32
    }

    pub fn send_interval_ms(&self) -> f32 {
        (self.interval_s * 1000.0) as f32
    }

    /// A pawn's extrapolation cap, in seconds.
    pub fn extrapolate_cap_s(&self) -> f32 {
        self.config.extrapolate_cap_ms.max(0.0) / 1000.0
    }

    /// Every class's extrapolation cap (NETC-46).
    pub fn extrapolate_caps(&self) -> ExtrapolationCaps {
        ExtrapolationCaps {
            pawn_s: self.extrapolate_cap_s(),
            vehicle_s: self.config.extrapolate_cap_vehicle_ms.max(0.0) / 1000.0,
        }
    }

    /// Takes new delay bounds and caps from the settings (NETC-46, read live). The tick rate
    /// stays; the delay moves into the new bounds now and render time never goes back.
    pub fn set_config(&mut self, config: InterpolationConfig) {
        self.config = InterpolationConfig {
            tick_hz: self.config.tick_hz,
            ..config
        };
        let (lo, hi) = self.bounds_s();
        self.delay_s = self.delay_s.clamp(lo, hi);
    }

    pub fn stats(&self) -> InterpolationStats {
        self.stats
    }

    /// Server states an entity's new buffer started from when it left prediction (NETC-46).
    pub(crate) fn note_seeded(&mut self, states: u64) {
        self.stats.seeded_states += states;
    }

    pub(crate) fn record(&mut self, frame: &SampleFrame) {
        self.starving = frame.starved;
        if frame.primed {
            self.stats.frames += 1;
            self.stats.starved_frames += u64::from(frame.starved);
        }
        self.stats.samples += frame.samples;
        self.stats.extrapolated += frame.extrapolated;
        self.stats.held += frame.held;
        self.stats.capped += frame.capped;
        self.stats.blend_outs += frame.blend_outs;
        self.stats.multiplier_refused += frame.multiplier_refused;
        self.stats.multiplier_clamped += frame.multiplier_clamped;
        self.stats.sweeps += u64::from(frame.sweeps);
        self.stats.blocked += frame.blocked;
        self.stats.sweeps_over_budget += frame.sweeps_over_budget;
    }
}

/// Where a remote entity is at a tick, for NETC-42's led proxies.
pub(crate) struct LedPose {
    pub entity: Entity,
    pub pose: (WorldPos, Quat),
    /// A tick earlier, and `pose` unless that was asked for. For one that is run on no further
    /// still a tick of its way.
    pub before: (WorldPos, Quat),
}

/// Samples one interpolated type each frame, type-erased.
pub(crate) trait Sampler: Send + Sync {
    fn run(
        &mut self,
        world: &mut World,
        render_tick: f64,
        delay_ticks: f64,
        caps: ExtrapolationCaps,
        smoothing: &SmoothingConfig,
        frame: &mut SampleFrame,
    );

    /// Each remote entity with a pose that is drawn (has a `VisualOffset`): the offset that would
    /// draw it at `render_tick`, the way [`Sampler::run`] draws it, appended to `out` (NETC-18's
    /// press poses).
    fn offsets_at(
        &mut self,
        world: &World,
        render_tick: f64,
        delay_ticks: f64,
        caps: ExtrapolationCaps,
        out: &mut Vec<(Entity, VisualOffset)>,
    );

    /// Sets the type's options (NETC-46).
    fn set_options(&mut self, options: InterpOptions);

    /// Each remote entity of this type with a pose and a collider, at server tick `tick`: its
    /// buffer sampled there (between states in a re-simulated tick, run on past the newest by
    /// at most `cap_s`), appended to `out` (NETC-42's led proxies). With `moving`, where each
    /// was a tick earlier too.
    fn leads_at(
        &mut self,
        world: &World,
        tick: u64,
        cap_s: f32,
        moving: bool,
        out: &mut Vec<LedPose>,
    );

    fn options(&self) -> InterpOptions;
}

type PressQuery<T> = QueryState<
    (
        Entity,
        &'static InterpolationBuffer<T>,
        &'static WorldTransform,
        Option<&'static NetVisualOffset>,
        Option<&'static Collider>,
    ),
    (
        Without<Predicted>,
        Without<Unspawned>,
        Without<crate::Lingering>,
        With<VisualOffset>,
    ),
>;

type LeadQuery<T> = QueryState<
    (Entity, &'static InterpolationBuffer<T>),
    (
        Without<Predicted>,
        Without<Unspawned>,
        Without<crate::Lingering>,
        With<Collider>,
    ),
>;

type Remote<T> = QueryState<
    (
        Entity,
        &'static mut InterpolationBuffer<T>,
        Option<&'static WorldTransform>,
        Option<&'static mut VisualOffset>,
        Option<&'static mut NetVisualOffset>,
        Option<&'static HandBack>,
        Option<&'static Collider>,
        Option<&'static crate::NetTeleport>,
    ),
    (Without<Predicted>, Without<Unspawned>),
>;

/// Where an entity the client stopped predicting was last drawn: its first interpolated draw
/// eases from there (NETC-05).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HandBack {
    pub drawn: WorldTransform,
}

impl Component for HandBack {}

type Taken<T> = QueryState<Entity, (With<InterpolationBuffer<T>>, With<Predicted>)>;

/// `a − b`.
pub(crate) fn delta(a: WorldPos, b: WorldPos) -> Vec3 {
    let (a, b): (DVec3, DVec3) = (a.0, b.0);
    Vec3::new((a.x - b.x) as f32, (a.y - b.y) as f32, (a.z - b.z) as f32)
}

/// The offset from `to` that keeps an entity drawn at `drawn`.
fn hold(drawn: WorldTransform, to: (WorldPos, Quat)) -> NetVisualOffset {
    NetVisualOffset {
        translation: delta(drawn.position, to.0),
        rotation: compose(drawn.rotation, to.1.inverse()),
        ..NetVisualOffset::default()
    }
}

pub(crate) struct TypedSampler<T: Component> {
    remote: Option<Remote<T>>,
    press: Option<PressQuery<T>>,
    lead: Option<LeadQuery<T>>,
    taken: Option<Taken<T>>,
    /// Entities to give a `VisualOffset`, reused.
    insert: Vec<(Entity, VisualOffset)>,
    /// Entities that became predicted, reused.
    left: Vec<Entity>,
    /// Handed-back entities' first smoothing offsets, reused.
    nets: Vec<(Entity, NetVisualOffset)>,
    /// Handed-back entities drawn this frame, reused.
    handed: Vec<Entity>,
    /// Sampled values of a type without a pose, for [`Drawn`], reused.
    values: Vec<(Entity, T)>,
    /// Entities whose teleport stamp moved this frame (NETC-26), reused.
    cuts: Vec<Entity>,
    /// Its class and delay multiplier (NETC-46).
    options: InterpOptions,
    /// Whether that has been logged for this type.
    warned: bool,
    _t: PhantomData<fn() -> T>,
}

impl<T: Component> TypedSampler<T> {
    pub(crate) fn new() -> Self {
        Self {
            remote: None,
            press: None,
            lead: None,
            taken: None,
            insert: Vec::new(),
            left: Vec::new(),
            nets: Vec::new(),
            handed: Vec::new(),
            values: Vec::new(),
            cuts: Vec::new(),
            options: InterpOptions::default(),
            warned: false,
            _t: PhantomData,
        }
    }
}

impl<T: Interpolated + Component> Sampler for TypedSampler<T> {
    fn run(
        &mut self,
        world: &mut World,
        render_tick: f64,
        delay_ticks: f64,
        caps: ExtrapolationCaps,
        smoothing: &SmoothingConfig,
        frame: &mut SampleFrame,
    ) {
        let cap_s = caps.for_class(self.options.class);
        // Entities the client predicts now: their buffer goes, and their drawn pose eases from
        // the interpolated one through the smoothing offset.
        self.left.clear();
        let taken = self.taken.get_or_insert_with(|| QueryState::new(world));
        self.left.extend(taken.iter(world));
        for &e in &self.left {
            let drawn = world.get::<InterpolationBuffer<T>>(e).and_then(|b| b.drawn);
            if let Some(drawn) = drawn {
                leave(world, e, drawn, smoothing);
            }
            let _ = world.remove::<InterpolationBuffer<T>>(e);
            let _ = world.remove::<Drawn<T>>(e);
        }

        self.insert.clear();
        self.values.clear();
        self.nets.clear();
        self.handed.clear();
        let half_life_s = smoothing.half_life_ms as f32 / 1000.0;
        let remote = self.remote.get_or_insert_with(|| QueryState::new(world));
        let multiplier = self.options.delay_multiplier;
        let mut refused_now = 0u64;
        let scene = world
            .resource::<euc_physics::PhysicsWorld>()
            .map(|p| p.query_statics());
        self.cuts.clear();
        for (e, buffer, wt, drawn, net, handback, collider, teleport) in remote.iter_mut(world) {
            // A teleport since the last frame (NETC-26): the buffer cuts at its tick.
            if let Some(t) = teleport {
                buffer.note_teleport(t);
            }
            // The type's multiplier, unless this entity's collider is hit-relevant: lag
            // compensation rewinds it to the shooter's one view time, so it is drawn there
            // (NETC-46; decided per entity on every draw, the collider flag the authority).
            let render_tick = if multiplier > 1.0 {
                if collider.is_some_and(|c| c.hit_relevant) {
                    if !buffer.multiplier_refused {
                        buffer.multiplier_refused = true;
                        refused_now += 1;
                    }
                    render_tick
                } else {
                    render_tick - delay_ticks * f64::from(multiplier - 1.0)
                }
            } else {
                render_tick
            };
            // A multiplied draw past a full buffer's oldest state is held there, counted.
            if multiplier > 1.0
                && buffer.len() == buffer.capacity()
                && buffer.oldest_tick().is_some_and(|o| render_tick < o as f64)
            {
                frame.multiplier_clamped += 1;
            }
            if !buffer.primed && buffer.brackets(render_tick) {
                buffer.primed = true;
            }
            frame.primed |= buffer.primed;
            let Some(sampled) = buffer.sample(render_tick, cap_s) else {
                continue;
            };
            frame.samples += 1;
            let pose = sampled.value().pose();
            let mut ran_on = false;
            if let Sampled::Extrapolated { age_s, .. } = &sampled {
                // Run on from the newest state, or held there (a still entity).
                let moved = pose != buffer.newest().and_then(Interpolated::pose);
                ran_on = moved;
                frame.extrapolated += u64::from(moved);
                frame.held += u64::from(!moved);
                frame.capped += u64::from(*age_s > cap_s);
            }
            let Some(pose) = pose else {
                self.values.push((e, sampled.value().clone()));
                continue;
            };
            // The frame that draws the pose across a teleport's cut: the entity's drawn
            // discontinuity count moves, once, so a rig following it, its motion vectors and its
            // animation cut on it (NETC-26, ruling A11). Only the type that carries the pose
            // counts it, so an entity with several interpolated types cuts once.
            if buffer.take_cut_drawn(render_tick) {
                self.cuts.push(e);
            }
            // A pose is drawn as an offset from the simulated one; none yet, nothing to draw.
            let Some(wt) = wt else {
                continue;
            };
            // A run-on stops short of static geometry (NETC-46): swept with the entity's own
            // collider, cast only while extrapolating, at most a frame's budget of casts.
            let pose = match (ran_on, scene.as_deref(), collider) {
                (true, Some(scene), Some(c)) => {
                    sweep_run_on(scene, buffer, c, pose, frame).unwrap_or(pose)
                }
                _ => pose,
            };
            let (pose, began) = buffer.blend_pose(render_tick, pose, ran_on);
            frame.blend_outs += u64::from(began);
            // The first draw of an entity the client stopped predicting keeps it where it was
            // last drawn, and the difference eases out like a correction.
            let mut net = net;
            let mut fresh = None;
            if buffer.drawn.is_none() {
                if let Some(h) = handback {
                    let n = NetVisualOffset {
                        half_life_s,
                        ..hold(h.drawn, pose)
                    };
                    match net.as_deref_mut() {
                        Some(slot) => *slot = n,
                        None => fresh = Some(n),
                    }
                    self.handed.push(e);
                } else if let (Some(n), Some(d)) = (net.as_deref_mut(), drawn.as_deref()) {
                    *n = NetVisualOffset {
                        half_life_s: n.half_life_s,
                        ..hold(wt.drawn(Some(d)), pose)
                    };
                }
            }
            if let Some(n) = fresh {
                self.nets.push((e, n));
            }
            let offset = remote_offset(wt, pose, fresh.as_ref().or(net.as_deref()));
            let shown = wt.drawn(Some(&offset));
            buffer.drawn = Some((shown.position, shown.rotation));
            match drawn {
                Some(d) => {
                    if *d != offset {
                        *d = offset;
                    }
                }
                None => self.insert.push((e, offset)),
            }
        }
        if refused_now > 0 {
            frame.multiplier_refused += refused_now;
            if !self.warned {
                self.warned = true;
                tracing::warn!(
                    "netcode: {} has a delay multiplier of {multiplier} but an entity of it has a hit-relevant collider; drawn at 1",
                    T::NAME
                );
            }
        }
        for &(e, offset) in &self.insert {
            let _ = world.insert(e, offset);
            // Drawn in the past from here on, so never between ticks as well (REND-17).
            euc_physics::PreviousTransform::exclude(world, e);
        }
        for &(e, net) in &self.nets {
            let _ = world.insert(e, net);
        }
        for &e in &self.handed {
            let _ = world.remove::<HandBack>(e);
        }
        for &e in &self.cuts {
            euc_physics::DrawnCuts::bump(world, e);
        }
        for (e, value) in self.values.drain(..) {
            match world.get_mut::<Drawn<T>>(e) {
                Some(d) => d.0 = value,
                None => {
                    let _ = world.insert(e, Drawn(value));
                }
            }
        }
    }

    fn offsets_at(
        &mut self,
        world: &World,
        render_tick: f64,
        delay_ticks: f64,
        caps: ExtrapolationCaps,
        out: &mut Vec<(Entity, VisualOffset)>,
    ) {
        let cap_s = caps.for_class(self.options.class);
        let press = self.press.get_or_insert_with(|| QueryState::new(world));
        let multiplier = self.options.delay_multiplier;
        for (e, buffer, wt, net, collider) in press.iter(world) {
            let render_tick = if multiplier > 1.0 && !collider.is_some_and(|c| c.hit_relevant) {
                render_tick - delay_ticks * f64::from(multiplier - 1.0)
            } else {
                render_tick
            };
            let Some(pose) = buffer
                .sample(render_tick, cap_s)
                .and_then(|s| s.value().pose())
            else {
                continue;
            };
            let pose = buffer.blended_at(render_tick, pose);
            out.push((e, remote_offset(wt, pose, net)));
        }
    }

    fn set_options(&mut self, options: InterpOptions) {
        self.options = options;
    }

    fn leads_at(
        &mut self,
        world: &World,
        tick: u64,
        cap_s: f32,
        moving: bool,
        out: &mut Vec<LedPose>,
    ) {
        let lead = self.lead.get_or_insert_with(|| QueryState::new(world));
        for (e, buffer) in lead.iter(world) {
            let sample = |tick: f64| buffer.sample(tick, cap_s).and_then(|s| s.value().pose());
            let Some(pose) = sample(tick as f64) else {
                continue;
            };
            let mut before = pose;
            if moving {
                let cap = f64::from(cap_s) / buffer.tick_s;
                let furthest = buffer.newest_tick().map_or(f64::MAX, |t| t as f64 + cap);
                let at = (tick as f64).min(furthest);
                // One that was placed here in this tick did not come from where it was.
                let placed = buffer
                    .cut
                    .is_some_and(|cut| cut as f64 > at - 1.0 && cut as f64 <= at);
                if !placed {
                    before = sample(at - 1.0).unwrap_or(pose);
                }
            }
            out.push(LedPose {
                entity: e,
                pose,
                before,
            });
        }
    }

    fn options(&self) -> InterpOptions {
        self.options
    }
}

/// Sweeps `buffer`'s entity from its newest state's pose to its run-on `to` against static
/// geometry, with its collider's shape (built once), and returns where it stops: 2 cm short of
/// a hit, or `to`. Past the frame's budget it holds the newest pose. `None` when it has no pose
/// or its collider's shape cannot be swept. Visual only: nothing lag compensation reads moves.
fn sweep_run_on<T: Interpolated>(
    scene: &euc_physics::SceneQuery,
    buffer: &mut InterpolationBuffer<T>,
    collider: &Collider,
    to: (WorldPos, Quat),
    frame: &mut SampleFrame,
) -> Option<(WorldPos, Quat)> {
    let from = buffer.newest().and_then(Interpolated::pose)?;
    if frame.sweeps >= MAX_EXTRAPOLATION_SWEEPS {
        frame.sweeps_over_budget += 1;
        return Some(from);
    }
    if buffer
        .sweep
        .as_ref()
        .is_none_or(|(s, _)| *s != collider.shape)
    {
        let built = euc_physics::SweepShape::new(&sweep_bound(&collider.shape)?).ok()?;
        buffer.sweep = Some((collider.shape.clone(), built));
    }
    let (_, shape) = buffer.sweep.as_ref()?;
    let dist = delta(to.0, from.0).length();
    if !dist.is_finite() || dist <= f32::EPSILON {
        return Some(to);
    }
    frame.sweeps += 1;
    let (pose, blocked) = sweep_pose(scene, shape, collider, from, to);
    if blocked {
        frame.blocked += 1;
    }
    Some(pose)
}

/// Sweeps a body with `collider` (its `shape` built once) from `from` to `to` against static
/// geometry and returns where it stops, 2 cm short of a hit, or `to`, and whether it was
/// blocked. The rotation is `to`'s either way (NETC-46, NETC-42).
pub(crate) fn sweep_pose(
    scene: &euc_physics::SceneQuery,
    shape: &euc_physics::SweepShape,
    collider: &Collider,
    from: (WorldPos, Quat),
    to: (WorldPos, Quat),
) -> ((WorldPos, Quat), bool) {
    let step = delta(to.0, from.0);
    let dist = step.length();
    if !dist.is_finite() || dist <= f32::EPSILON {
        return (to, false);
    }
    let dir = step / dist;
    let local = from.1.rotate(collider.local.translation);
    let origin = WorldPos(DVec3::new(
        from.0 .0.x + f64::from(local.x),
        from.0 .0.y + f64::from(local.y),
        from.0 .0.z + f64::from(local.z),
    ));
    let rot = compose(from.1, collider.local.rotation);
    let Some(hit) = scene.sweep_statics(shape, origin, rot, dir, dist, &Default::default()) else {
        return (to, false);
    };
    let go = (hit.distance - SWEEP_STOP_M).max(0.0);
    let moved = dir * go;
    (
        (
            WorldPos(DVec3::new(
                from.0 .0.x + f64::from(moved.x),
                from.0 .0.y + f64::from(moved.y),
                from.0 .0.z + f64::from(moved.z),
            )),
            to.1,
        ),
        true,
    )
}

/// The shape an extrapolation sweep casts for `shape` (NETC-46): a sphere, capsule or box as it
/// is, and a box bounding a cylinder or convex hull. A mesh, height field or cooked shape is not
/// swept: it is static geometry in practice, which never extrapolates.
pub(crate) fn sweep_bound(shape: &euc_physics::ShapeRef) -> Option<euc_physics::ShapeRef> {
    use euc_physics::ShapeRef;
    match shape {
        ShapeRef::Sphere { .. } | ShapeRef::Capsule { .. } | ShapeRef::Box { .. } => {
            Some(shape.clone())
        }
        ShapeRef::Cylinder {
            half_height,
            radius,
        } => Some(ShapeRef::Box {
            half_extents: Vec3::new(*radius, *half_height, *radius),
        }),
        ShapeRef::ConvexHull { points } => {
            let half = points.iter().fold(Vec3::ZERO, |m, p| {
                Vec3::new(m.x.max(p.x.abs()), m.y.max(p.y.abs()), m.z.max(p.z.abs()))
            });
            Some(ShapeRef::Box { half_extents: half })
        }
        _ => None,
    }
}

/// The offset from the simulated pose `wt` to `pose`, then `net` on top.
fn remote_offset(
    wt: &WorldTransform,
    pose: (WorldPos, Quat),
    net: Option<&NetVisualOffset>,
) -> VisualOffset {
    let mut translation = delta(pose.0, wt.position);
    let mut rotation = compose(pose.1, wt.rotation.inverse());
    if let Some(n) = net {
        translation += n.translation;
        rotation = compose(n.rotation, rotation);
    }
    VisualOffset {
        translation,
        rotation,
    }
}

/// An interpolated entity the client now predicts, last drawn at `drawn`: its smoothing offset
/// takes it from there to the predicted pose and decays, so the drawn pose eases instead of
/// jumping ahead.
fn leave(world: &mut World, e: Entity, drawn: (WorldPos, Quat), smoothing: &SmoothingConfig) {
    // Predicted from now on: tick interpolation may track it again (REND-17).
    euc_physics::PreviousTransform::include(world, e);
    let Some(wt) = world.get::<WorldTransform>(e).copied() else {
        return;
    };
    if world.get::<NoVisualSmoothing>(e).is_some() || smoothing.half_life_ms == 0 {
        let _ = world.insert(e, VisualOffset::default());
        let _ = world.remove::<NetVisualOffset>(e);
        return;
    }
    let net = NetVisualOffset {
        half_life_s: smoothing.half_life_ms as f32 / 1000.0,
        ..hold(
            WorldTransform {
                position: drawn.0,
                rotation: drawn.1,
            },
            (wt.position, wt.rotation),
        )
    };
    let _ = world.insert(
        e,
        VisualOffset {
            translation: net.translation,
            rotation: net.rotation,
        },
    );
    let _ = world.insert(e, net);
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_reflect::Reflect;
    use euc_transport::NetCodec;

    #[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
    #[replicated(stream = snapshot, condition = All)]
    struct Dot {
        x: f32,
        v: f32,
        on: bool,
    }
    impl Component for Dot {}

    impl Interpolated for Dot {
        fn interpolate(a: &Self, b: &Self, t: f32, dt_s: f32) -> Self {
            Self {
                x: hermite(a.x, a.v, b.x, b.v, t, dt_s),
                v: a.v + (b.v - a.v) * t,
                on: a.on,
            }
        }

        fn extrapolate(last: &Self, dt_s: f32) -> Self {
            Self {
                x: last.x + last.v * dt_s,
                ..*last
            }
        }
    }

    fn dot(x: f32) -> Dot {
        Dot {
            x,
            v: 60.0,
            on: x >= 2.0,
        }
    }

    #[test]
    fn hermite_meets_both_ends_and_follows_constant_velocity() {
        assert_eq!(hermite(1.0, 5.0, 3.0, -2.0, 0.0, 0.5), 1.0);
        assert!((hermite(1.0, 5.0, 3.0, -2.0, 1.0, 0.5) - 3.0).abs() < 1e-6);
        // 2 m/s for 0.5 s: 1 m, and Hermite is exact on a straight line.
        for t in [0.25, 0.5, 0.75] {
            assert!((hermite(0.0, 2.0, 1.0, 2.0, t, 0.5) - t).abs() < 1e-6);
        }
    }

    #[test]
    fn lerp_angle_takes_the_short_way_round() {
        use std::f32::consts::PI;
        let a = lerp_angle(PI - 0.1, -PI + 0.1, 0.5);
        assert!((a.abs() - PI).abs() < 1e-5, "{a}");
        assert!((lerp_angle(0.0, 1.0, 0.25) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn the_buffer_samples_between_states_and_steps_discrete_fields() {
        let mut b = InterpolationBuffer::new(60);
        b.push(10, 0.0, dot(0.0));
        b.push(12, 0.0, dot(2.0));
        assert!(b.brackets(11.0));
        let Some(Sampled::Interpolated(s)) = b.sample(11.0, 0.1) else {
            panic!()
        };
        assert!((s.x - 1.0).abs() < 1e-5, "{s:?}");
        assert!(!s.on, "a discrete field steps at the later state's tick");
        // Before the oldest: held there.
        assert_eq!(b.sample(9.0, 0.1), Some(Sampled::Interpolated(dot(0.0))));
        assert_eq!(b.sample(12.0, 0.1), Some(Sampled::Interpolated(dot(2.0))));
        assert!(!b.starved(12.0));
        assert!(b.starved(12.5));
    }

    #[test]
    fn extrapolation_is_capped() {
        let mut b = InterpolationBuffer::new(60);
        b.push(10, 0.0, dot(0.0));
        // 3 ticks past the newest is 50 ms, under a 100 ms cap: 60 m/s × 0.05 s.
        let Some(Sampled::Extrapolated { value, age_s }) = b.sample(13.0, 0.1) else {
            panic!()
        };
        assert!((age_s - 0.05).abs() < 1e-6);
        assert!((value.x - 3.0).abs() < 1e-4, "{value:?}");
        // 30 ticks is 500 ms: it stops at the cap.
        let Some(Sampled::Extrapolated { value, age_s }) = b.sample(40.0, 0.1) else {
            panic!()
        };
        assert!((age_s - 0.5).abs() < 1e-6);
        assert!((value.x - 6.0).abs() < 1e-4, "{value:?}");
    }

    #[test]
    fn the_buffer_keeps_the_newest_states_in_tick_order() {
        let mut b = InterpolationBuffer::new(60);
        for t in [5, 3, 4, 4, 9, 1] {
            b.push(t, t as f64, dot(t as f32));
        }
        assert_eq!(b.oldest_tick(), Some(1));
        assert_eq!(b.newest_tick(), Some(9));
        assert_eq!(b.len(), 5);
        for t in 10..20 {
            b.push(t, 0.0, dot(t as f32));
        }
        assert_eq!(b.len(), INTERPOLATION_STATES);
        assert_eq!(b.oldest_tick(), Some(12));
        // Older than every state of a full buffer: dropped.
        b.push(2, 0.0, dot(2.0));
        assert_eq!(b.oldest_tick(), Some(12));
        // Out of order inside it: kept in place.
        b.push(1000, 0.0, dot(0.0));
        b.push(500, 0.0, dot(0.0));
        assert_eq!(b.newest_tick(), Some(1000));
        assert_eq!(b.oldest_tick(), Some(14));
    }

    /// Server ticks arriving once a frame at 60 Hz, with no jitter.
    fn steady(clock: &mut InterpolationClock, frames: u64, from: u64) {
        for i in 0..frames {
            clock.tick_render(1.0 / 60.0);
            clock.on_server_tick(from + i);
            clock.record(&SampleFrame::default());
            clock.advance(1.0 / 60.0);
        }
    }

    #[test]
    fn the_delay_settles_on_one_and_a_half_send_intervals() {
        let mut clock = InterpolationClock::new(InterpolationConfig::default());
        steady(&mut clock, 600, 1000);
        assert!(
            (clock.delay_ms() - 25.0).abs() < 0.1,
            "{}",
            clock.delay_ms()
        );
        let rt = clock.render_tick().unwrap();
        // The newest tick, 1599, arrived this frame; render time is 1.5 ticks behind it.
        assert!((rt - 1597.5).abs() < 0.01, "{rt}");
    }

    #[test]
    fn the_delay_grows_fast_on_starvation_and_shrinks_slowly() {
        let mut clock = InterpolationClock::new(InterpolationConfig::default());
        steady(&mut clock, 120, 1000);
        let before = clock.render_tick().unwrap();
        // Six starved frames (100 ms) take the delay to its ceiling.
        for _ in 0..6 {
            clock.tick_render(1.0 / 60.0);
            clock.record(&SampleFrame {
                primed: true,
                starved: true,
                ..SampleFrame::default()
            });
            clock.advance(1.0 / 60.0);
        }
        assert!(
            (clock.delay_ms() - 100.0).abs() < 0.01,
            "{}",
            clock.delay_ms()
        );
        // Render time held still while the delay grew; it never went back.
        assert!(clock.render_tick().unwrap() >= before);
        assert_eq!(clock.stats().starved_frames, 6);
        // Healthy for 10 s: 2 ms a second back down.
        clock.record(&SampleFrame::default());
        steady(&mut clock, 600, 1126);
        assert!(
            (clock.delay_ms() - 80.0).abs() < 0.2,
            "{}",
            clock.delay_ms()
        );
    }

    #[test]
    fn jitter_and_a_slower_send_rate_widen_the_delay_within_its_bounds() {
        // Every tick sent, in blocks of 8: one block on time, the next 2 frames late.
        let mut clock = InterpolationClock::new(InterpolationConfig::default());
        let arrives = |k: u64| k + 2 * ((k / 8) % 2);
        let mut next = 0u64;
        for f in 0..1200u64 {
            clock.tick_render(1.0 / 60.0);
            let mut heard = None;
            while arrives(next) <= f {
                heard = Some(next);
                next += 1;
            }
            if let Some(k) = heard {
                clock.on_server_tick(1000 + k);
            }
            clock.advance(1.0 / 60.0);
        }
        let jittery = clock.delay_ms();
        assert!(clock.jitter_ms() > 5.0, "{}", clock.jitter_ms());
        assert!(jittery > 25.0 + 2.0 * 5.0 && jittery <= 100.0, "{jittery}");
        // A tick heard every other frame: 1.5 × 33 ms.
        let mut slow = InterpolationClock::new(InterpolationConfig::default());
        for f in 0..600u64 {
            slow.tick_render(1.0 / 60.0);
            if f % 2 == 0 {
                slow.on_server_tick(1000 + f);
            }
            slow.advance(1.0 / 60.0);
        }
        assert!((slow.delay_ms() - 50.0).abs() < 0.5, "{}", slow.delay_ms());
        // The ceiling holds.
        let mut tight = InterpolationClock::new(InterpolationConfig {
            delay_max_ms: 20.0,
            ..InterpolationConfig::default()
        });
        steady(&mut tight, 300, 0);
        assert!((tight.delay_ms() - 20.0).abs() < 0.01);
    }

    #[test]
    fn a_jump_in_server_time_restarts_the_estimate() {
        let mut clock = InterpolationClock::new(InterpolationConfig::default());
        steady(&mut clock, 120, 1000);
        clock.tick_render(1.0 / 60.0);
        clock.on_server_tick(50_000);
        clock.advance(1.0 / 60.0);
        let rt = clock.render_tick().unwrap();
        assert!((rt - 49_998.5).abs() < 0.01, "{rt}");
        // An old tick changes nothing.
        clock.on_server_tick(10);
        clock.advance(0.0);
        assert!((clock.render_tick().unwrap() - rt).abs() < 1e-9);
    }
}
