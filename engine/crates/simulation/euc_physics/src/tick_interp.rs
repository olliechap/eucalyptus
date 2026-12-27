//! Render interpolation of ticked transforms (REND-17).
//!
//! The simulation moves entities once a tick; a display draws several frames a tick. A tracked
//! entity is drawn between its last two tick poses at the frame's [`TickAlpha`], so it moves
//! every frame. This is presentation only:
//!
//! - [`PreviousTransform`] is the pose a tracked entity had when the current tick began. It is
//!   stored sparse, so tracking never moves an entity between archetype tables, and it is not
//!   reflected, so it is in no snapshot, state hash, rollback or replicated state.
//! - [`TickAlpha`] is the frame's interpolation factor. It is 1 from the start of a frame
//!   ([`reset_tick_alpha`], in `PumpOs`) and again as each tick begins ([`record_previous`]),
//!   and at 1 [`drawn_transform`](crate::drawn_transform) is exactly the pose it was before
//!   interpolation existed. Only `LateLatch`, `Extract` and `Present` see the frame's alpha.
//!   Everything before them (`PumpOs`, `InputSample`, `NetReceive`, where netcode
//!   re-simulates, `Tick`, `PostTick`, `NetSend`, `AgentSync`) sees the uninterpolated drawn
//!   pose, so the simulation cannot read a frame's alpha.
//! - Tracked by default: every entity with a [`WorldTransform`], a dynamic or kinematic
//!   [`RigidBody`], no `ChildOf` and no [`NoTickInterpolation`], from the first record after
//!   it has all three, at its pose then (never from a default pose). A child is never tracked
//!   by default; it is drawn rigidly with its nearest tracked ancestor. A mover without a body
//!   is tracked with [`PreviousTransform::track`].
//!
//! Whatever moves a tracked entity outside the `Tick` phase must say what the move was: a
//! correction that the entity should keep moving through shifts the previous pose by the same
//! amount ([`PreviousTransform::shift`]: netcode's reconcile in `NetReceive`), and a
//! discontinuity (a teleport, a respawn) snaps ([`PreviousTransform::snap`]), which draws the
//! current pose until the next tick begins. There is no distance heuristic: a fast projectile
//! moves metres a tick.
//!
//! Wiring. Under the kernel's frame loop, [`TickInterpolationPlugin`] resets the alpha to 1
//! first in `PumpOs`, records at [`RECORD_PREVIOUS_ORDER`] in `Tick`, before anything moves an
//! entity (netcode's prediction runs at -10, the world schedule at 0), and publishes the
//! clock's alpha at [`PUBLISH_ALPHA_ORDER`] in `LateLatch`. A game that steps its world by hand
//! calls [`reset_tick_alpha`] as its frame begins (before it receives from the network),
//! [`TickRecorder::record`] before each tick and [`publish_tick_alpha`] before it draws. Only
//! windowed clients install either: servers, bots, scenarios and determinism runs record
//! nothing and draw at alpha 1.
//!
//! This previous pose is the tick's. The renderer's `GpuScene` keeps another, the previous
//! frame's, for motion vectors.

use std::sync::{Arc, Mutex};

use euc_ecs::{ChildOf, Component, Entity, QueryState, Resource, With, Without, World};
use euc_kernel::{App, EnginePlugin, FramePhase};
use euc_math::{DVec3, Quat, Vec3, WorldPos};

use crate::ecs::{quat_mul_normalized, RigidBody, VisualOffset, WorldTransform, DRAWN_DEPTH};
use crate::types::BodyKind;

/// The order of the record in the kernel's `Tick` phase: before everything that moves an
/// entity in a tick. Netcode asserts it is below its own tick order.
pub const RECORD_PREVIOUS_ORDER: i32 = -100;
/// The order the frame's alpha is published at in `LateLatch`: before `input.late_latch` (0)
/// and any frame presentation after it.
pub const PUBLISH_ALPHA_ORDER: i32 = -100;

/// The order the alpha is reset at in `PumpOs`: first in the frame.
pub const RESET_ALPHA_ORDER: i32 = i32::MIN;

const PREVIOUS_NAME: &str = "euc_physics::PreviousTransform";
const OPT_OUT_NAME: &str = "euc_physics::NoTickInterpolation";

/// The pose a tracked entity had when the current tick began. Cosmetic: see the module docs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviousTransform {
    pub pose: WorldTransform,
    /// Set by a discontinuity: the current pose is drawn, with no blend, until the next tick
    /// begins.
    pub teleport: bool,
    /// How many discontinuities the entity has had, wrapping: [`snap`](Self::snap), and
    /// [`shift`](Self::shift) with `teleport`, add one, and [`hand_over`](Self::hand_over) copies it. The record
    /// clears `teleport` as the next tick begins, which a frame that runs two ticks does before
    /// it draws; this count is still changed then. A drawer that keeps the count it last drew
    /// an entity with ([`drawn_snaps`]) and sees it change moves the entity's motion history
    /// with it, as the character feature does with `GpuScene::teleport` (REND-28).
    pub snaps: u32,
}

impl Component for PreviousTransform {}

/// Discontinuities of an entity drawn outside tick interpolation (one with
/// [`NoTickInterpolation`], such as netcode's remote entities), wrapping: whoever draws it bumps
/// the count when it moves it by a teleport, as [`PreviousTransform::snap`] does for a tracked
/// one. [`drawn_snaps`] reads it for an entity that is not tracked, so a camera following it and
/// a drawer keeping motion history cut (NETC-26).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawnCuts(pub u32);

impl Component for DrawnCuts {}

impl DrawnCuts {
    /// Adds one to `entity`'s count, giving it one first if it has none.
    pub fn bump(world: &mut World, entity: Entity) {
        match world.get_mut::<DrawnCuts>(entity) {
            Some(c) => c.0 = c.0.wrapping_add(1),
            None => {
                world.register_component::<DrawnCuts>("euc_physics::DrawnCuts", true);
                let _ = world.insert(entity, DrawnCuts(1));
            }
        }
    }
}

/// Keeps an entity out of tick interpolation: it is never tracked by default. Netcode sets it
/// on the remote entities it already draws in the past (NETC-05).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoTickInterpolation;

impl Component for NoTickInterpolation {}

/// The frame's interpolation factor between the last two ticks, in `[0, 1]`. Absent, or 1, the
/// current pose is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TickAlpha(pub f32);

impl Resource for TickAlpha {}

/// Set by a frame that ran fewer ticks than were due, until a tick runs again.
#[derive(Clone, Copy, Debug, Default)]
struct TickHeld(bool);

impl Resource for TickHeld {}

/// Registers the two components sparse. Storage is fixed at a type's first registration or
/// insert, so every path that may insert one calls this first.
pub fn register_tick_interpolation(world: &mut World) {
    world.register_component::<PreviousTransform>(PREVIOUS_NAME, true);
    world.register_component::<NoTickInterpolation>(OPT_OUT_NAME, true);
}

impl PreviousTransform {
    /// Tracks `entity` from its current pose: for a mover without a body. False when it has no
    /// [`WorldTransform`] or is kept out ([`NoTickInterpolation`]). An entity already tracked
    /// keeps its previous pose.
    pub fn track(world: &mut World, entity: Entity) -> bool {
        register_tick_interpolation(world);
        if world.get::<NoTickInterpolation>(entity).is_some() {
            return false;
        }
        let Some(pose) = world.get::<WorldTransform>(entity).copied() else {
            return false;
        };
        if world.get::<PreviousTransform>(entity).is_none() {
            let _ = world.insert(
                entity,
                PreviousTransform {
                    pose,
                    teleport: false,
                    snaps: 0,
                },
            );
        }
        true
    }

    /// Marks a discontinuity: `entity` is drawn at its current pose until the next tick begins.
    /// Call it after moving the entity. Nothing happens to an entity that is not tracked.
    pub fn snap(world: &mut World, entity: Entity) {
        if let Some(previous) = world.get_mut::<PreviousTransform>(entity) {
            previous.teleport = true;
            previous.snaps = previous.snaps.wrapping_add(1);
        }
    }

    /// Moves the previous pose with a correction that moved the current one outside a tick:
    /// `translation` added and `rotation` applied before (`rotation · previous`), so the whole
    /// segment the entity is drawn along moves with the simulation. With `teleport`, the
    /// correction was a discontinuity and the entity snaps as well. Nothing happens to an
    /// entity that is not tracked.
    pub fn shift(
        world: &mut World,
        entity: Entity,
        translation: Vec3,
        rotation: Quat,
        teleport: bool,
    ) {
        if let Some(previous) = world.get_mut::<PreviousTransform>(entity) {
            previous.pose.position = previous.pose.position.offset(translation);
            previous.pose.rotation = quat_mul_normalized(rotation, previous.pose.rotation);
            previous.teleport |= teleport;
            previous.snaps = previous.snaps.wrapping_add(u32::from(teleport));
        }
    }

    /// Takes `entity` out of tick interpolation and keeps it out ([`NoTickInterpolation`]).
    pub fn exclude(world: &mut World, entity: Entity) {
        register_tick_interpolation(world);
        let _ = world.remove::<PreviousTransform>(entity);
        if world.get::<NoTickInterpolation>(entity).is_none() {
            let _ = world.insert(entity, NoTickInterpolation);
        }
    }

    /// Undoes [`exclude`](Self::exclude): the entity is tracked by default again from the next
    /// record, at its pose then.
    pub fn include(world: &mut World, entity: Entity) {
        let _ = world.remove::<NoTickInterpolation>(entity);
    }

    /// `to` takes `from`'s place on screen: it is let back into tick interpolation
    /// ([`NoTickInterpolation`] removed) and gets `from`'s previous pose, `teleport` and `snaps` included,
    /// or loses its own when `from` has none. Give `to` the `WorldTransform` of `from` as well.
    /// Netcode calls it when the server's entity replaces a client's predicted copy (NETC-22):
    /// on a frame with no tick, `to` is then drawn where `from` would have been, not a part of
    /// a tick's motion ahead of it.
    pub fn hand_over(world: &mut World, from: Entity, to: Entity) {
        register_tick_interpolation(world);
        let _ = world.remove::<NoTickInterpolation>(to);
        match world.get::<PreviousTransform>(from).copied() {
            Some(previous) => {
                let _ = world.insert(to, previous);
            }
            None => {
                let _ = world.remove::<PreviousTransform>(to);
            }
        }
    }
}

// Read only: a writing query over a sparse component collects its column on every run
// (`euc_ecs`), which would allocate each tick. The writes go through `World::get_mut`.
type Tracked = QueryState<(Entity, &'static WorldTransform, &'static PreviousTransform)>;
type Untracked = QueryState<
    (Entity, &'static WorldTransform, &'static RigidBody),
    (
        Without<PreviousTransform>,
        Without<ChildOf>,
        Without<NoTickInterpolation>,
    ),
>;
type Orphaned = QueryState<Entity, (With<PreviousTransform>, With<NoTickInterpolation>)>;

/// The record at the start of a tick, with its queries and scratch kept across ticks, so a
/// steady tick allocates nothing.
#[derive(Default)]
pub struct TickRecorder {
    tracked: Option<Tracked>,
    untracked: Option<Untracked>,
    orphaned: Option<Orphaned>,
    fresh: Vec<(Entity, WorldTransform)>,
    out: Vec<Entity>,
}

impl std::fmt::Debug for TickRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TickRecorder").finish_non_exhaustive()
    }
}

impl TickRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Call as a tick begins, before anything moves an entity: every tracked entity's previous
    /// pose becomes its current one and its teleport flag clears, entities tracked by default
    /// (module docs) start being tracked at their current pose, and [`TickAlpha`] becomes 1,
    /// so nothing in the tick sees a frame's alpha.
    pub fn record(&mut self, world: &mut World) {
        if self.tracked.is_none() {
            register_tick_interpolation(world);
        }
        // An entity opted out after it was tracked stops being drawn between ticks.
        let orphaned = self.orphaned.get_or_insert_with(|| QueryState::new(world));
        self.out.clear();
        self.out.extend(orphaned.iter(world));
        for &e in &self.out {
            let _ = world.remove::<PreviousTransform>(e);
        }
        let tracked = self.tracked.get_or_insert_with(|| QueryState::new(world));
        self.fresh.clear();
        self.fresh.extend(
            tracked
                .iter(world)
                .filter(|(_, current, previous)| previous.pose != **current || previous.teleport)
                .map(|(e, current, _)| (e, *current)),
        );
        for &(e, pose) in &self.fresh {
            if let Some(previous) = world.get_mut::<PreviousTransform>(e) {
                previous.pose = pose;
                previous.teleport = false;
            }
        }
        let untracked = self.untracked.get_or_insert_with(|| QueryState::new(world));
        self.fresh.clear();
        self.fresh.extend(
            untracked
                .iter(world)
                .filter(|(_, _, body)| body.kind != BodyKind::Static)
                .map(|(e, t, _)| (e, *t)),
        );
        for &(e, pose) in &self.fresh {
            let _ = world.insert(
                e,
                PreviousTransform {
                    pose,
                    teleport: false,
                    snaps: 0,
                },
            );
        }
        set_alpha(world, 1.0);
        if let Some(held) = world.resource_mut::<TickHeld>() {
            held.0 = false;
        }
    }
}

/// [`TickRecorder::record`] with a recorder made for this call (it allocates its queries): for
/// tests and a world stepped a few times. A game that steps its world by hand keeps a
/// [`TickRecorder`].
pub fn record_previous(world: &mut World) {
    TickRecorder::new().record(world);
}

fn set_alpha(world: &mut World, alpha: f32) {
    match world.resource_mut::<TickAlpha>() {
        Some(slot) => slot.0 = alpha,
        None => world.insert_resource(TickAlpha(alpha)),
    }
}

/// Publishes the frame's alpha, for a world stepped by hand: call it after the frame's ticks
/// and before anything draws. `clock_alpha` is `TickClock::alpha()`. When the frame ran fewer
/// ticks than the clock made due (`ticks_ran < ticks_due`: Play paused or stepping), the alpha
/// is 1, and it stays 1 on the frames after it until a tick runs again, so those frames show
/// the newest tick exactly and a paused game holds still while its clock runs on.
pub fn publish_tick_alpha(world: &mut World, clock_alpha: f32, ticks_ran: u32, ticks_due: u32) {
    let was_held = world.resource::<TickHeld>().is_some_and(|h| h.0);
    let held = ticks_ran < ticks_due || (was_held && ticks_ran == 0);
    if held != was_held {
        match world.resource_mut::<TickHeld>() {
            Some(slot) => slot.0 = held,
            None => world.insert_resource(TickHeld(held)),
        }
    }
    let alpha = if held || !clock_alpha.is_finite() {
        1.0
    } else {
        clock_alpha.clamp(0.0, 1.0)
    };
    set_alpha(world, alpha);
}

/// Sets the alpha back to 1 as a frame begins, so nothing before the frame's `LateLatch` reads
/// the alpha the last frame drew with: netcode re-simulates in `NetReceive`, before the frame's
/// first tick resets it. Does nothing in a world with no [`TickAlpha`], and leaves a paused
/// game's hold as it is.
pub fn reset_tick_alpha(world: &mut World) {
    if let Some(slot) = world.resource_mut::<TickAlpha>() {
        slot.0 = 1.0;
    }
}

/// The frame's alpha when it asks for a blend: `None` at 1 or above, or with no [`TickAlpha`].
pub(crate) fn blend_alpha(world: &World) -> Option<f32> {
    let alpha = world.resource::<TickAlpha>()?.0;
    (alpha < 1.0).then_some(alpha.max(0.0))
}

impl WorldTransform {
    /// This pose, the current one, blended from `previous` at `alpha`: the position lerped in
    /// `f64` and the rotation slerped the short way. Exactly `previous` at alpha 0 and exactly
    /// `self` at alpha 1 or above, with no `previous`, or after a teleport.
    pub fn interpolated(&self, previous: Option<&PreviousTransform>, alpha: f32) -> WorldTransform {
        let Some(previous) = previous else {
            return *self;
        };
        if alpha >= 1.0 || previous.teleport || previous.pose == *self {
            return *self;
        }
        if alpha <= 0.0 {
            return previous.pose;
        }
        let (a, b) = (previous.pose.position.0, self.position.0);
        let f = f64::from(alpha);
        let (qa, qb) = (previous.pose.rotation, self.rotation);
        let rotation = if qa == qb { qb } else { qa.slerp(qb, alpha) };
        WorldTransform {
            position: WorldPos(DVec3::new(
                a.x + (b.x - a.x) * f,
                a.y + (b.y - a.y) * f,
                a.z + (b.z - a.z) * f,
            )),
            rotation,
        }
    }
}

/// The [`snaps`](PreviousTransform::snaps) count of the nearest of `entity` and its `ChildOf`
/// ancestors that is tracked: the holder [`drawn_transform`](crate::drawn_transform) blends
/// `entity` with. 0 when none is tracked. A drawer that keeps motion history (motion vectors)
/// compares it with the count it last drew `entity` with, and on a change draws the new pose
/// with no motion (REND-28). It reads the same at every alpha.
///
/// An entity with a [`DrawnOn`](crate::DrawnOn) counts those of the entity it is on too.
pub fn drawn_snaps(world: &World, entity: Entity) -> u32 {
    crate::drawn_on::snaps(world, entity).unwrap_or_else(|| own_snaps(world, entity))
}

/// [`drawn_snaps`] of an entity that is drawn on no other.
pub(crate) fn own_snaps(world: &World, entity: Entity) -> u32 {
    let mut at = entity;
    for _ in 0..DRAWN_DEPTH {
        if let Some(previous) = world.get::<PreviousTransform>(at)
            && world.get::<WorldTransform>(at).is_some()
        {
            return previous.snaps;
        }
        // Not tracked, and drawn by its own discontinuities (NETC-26).
        if let Some(cuts) = world.get::<DrawnCuts>(at) {
            return cuts.0;
        }
        match world.get::<ChildOf>(at) {
            Some(ChildOf(parent)) => at = *parent,
            None => return 0,
        }
    }
    0
}

/// A tracked entity on the walk: its current pose and the one it is drawn at.
#[derive(Clone, Copy)]
struct Holder {
    entity: Entity,
    current: WorldTransform,
    drawn: WorldTransform,
}

/// `pose`, an entity's current pose, carried rigidly by a holder that moved from `current` to
/// `drawn`: the same offset from the holder, turned with it.
pub(crate) fn carried(
    pose: &WorldTransform,
    current: &WorldTransform,
    drawn: &WorldTransform,
) -> WorldTransform {
    let turn = quat_mul_normalized(drawn.rotation, current.rotation.inverse());
    WorldTransform {
        position: drawn
            .position
            .offset(turn.rotate(pose.position.relative_to(current.position))),
        rotation: quat_mul_normalized(turn, pose.rotation),
    }
}

/// The drawn pose of `entity` at a blending `alpha` (below 1), in one walk up its `ChildOf`
/// chain: first the interpolated pose, from the nearest of itself and its ancestors that is
/// tracked, applied rigidly to a descendant; then the nearest [`VisualOffset`], applied about
/// its holder's interpolated pose.
pub(crate) fn drawn_blended(
    world: &World,
    entity: Entity,
    t: &WorldTransform,
    alpha: f32,
) -> WorldTransform {
    // The nearest tracked holder at or above the entity, and the nearest at or above the
    // offset's holder (the same one unless the entity's is below the offset's): each as its
    // current and interpolated pose.
    let mut holder: Option<Holder> = None;
    let mut pivot_holder: Option<Holder> = None;
    let mut offset: Option<(Entity, VisualOffset, WorldTransform)> = None;
    let mut at = entity;
    let mut depth = 0;
    loop {
        if depth == DRAWN_DEPTH {
            euc_diagnostics::record_check_failure(
                "drawn_transform: more than 16 ChildOf links; drawn at the simulated pose",
            );
            return *t;
        }
        depth += 1;
        let here = world.get::<WorldTransform>(at);
        if offset.is_none()
            && let Some(o) = world.get::<VisualOffset>(at)
        {
            let Some(pivot) = here else {
                // An offset on an entity with no pose moves nothing, as before.
                break;
            };
            offset = Some((at, *o, *pivot));
        }
        if let (Some(previous), Some(current)) = (world.get::<PreviousTransform>(at), here) {
            let found = Holder {
                entity: at,
                current: *current,
                drawn: current.interpolated(Some(previous), alpha),
            };
            if holder.is_none() {
                holder = Some(found);
            }
            if offset.is_some() && pivot_holder.is_none() {
                pivot_holder = Some(found);
            }
        }
        if offset.is_some() && pivot_holder.is_some() {
            break;
        }
        match world.get::<ChildOf>(at) {
            Some(ChildOf(parent)) => at = *parent,
            None => break,
        }
    }
    // A holder's own pose is its blend exactly; a descendant's is carried by it.
    let place = |of: Entity, pose: &WorldTransform, by: Option<Holder>| match by {
        Some(h) if h.entity == of => h.drawn,
        Some(h) if h.current != h.drawn => carried(pose, &h.current, &h.drawn),
        _ => *pose,
    };
    let own = place(entity, t, holder);
    let Some((owner, offset, pivot)) = offset else {
        return own;
    };
    if owner == entity {
        return own.drawn(Some(&offset));
    }
    let pivot = place(owner, &pivot, pivot_holder);
    let arm = offset
        .rotation
        .rotate(own.position.relative_to(pivot.position));
    WorldTransform {
        position: pivot.position.offset(offset.translation + arm),
        rotation: quat_mul_normalized(offset.rotation, own.rotation),
    }
}

/// Tick interpolation under the kernel's frame loop, for a windowed client's world: the record
/// as each tick begins and the clock's alpha before the frame is extracted. See the module docs.
pub struct TickInterpolationPlugin {
    pub world: Arc<Mutex<World>>,
}

impl TickInterpolationPlugin {
    pub fn new(world: Arc<Mutex<World>>) -> Self {
        Self { world }
    }
}

impl EnginePlugin for TickInterpolationPlugin {
    fn name(&self) -> &'static str {
        "physics.tick_interpolation"
    }

    fn build(&self, app: &mut App) {
        if let Ok(mut world) = self.world.lock() {
            register_tick_interpolation(&mut world);
        }
        let world = self.world.clone();
        app.frame_loop_mut().add_phase_callback(
            FramePhase::PumpOs,
            RESET_ALPHA_ORDER,
            "physics.reset_tick_alpha",
            move |_| {
                if let Ok(mut world) = world.lock() {
                    reset_tick_alpha(&mut world);
                }
            },
        );
        let world = self.world.clone();
        let mut recorder = TickRecorder::new();
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            RECORD_PREVIOUS_ORDER,
            "physics.record_previous",
            move |_| {
                if let Ok(mut world) = world.lock() {
                    recorder.record(&mut world);
                }
            },
        );
        let world = self.world.clone();
        app.frame_loop_mut().add_phase_callback(
            FramePhase::LateLatch,
            PUBLISH_ALPHA_ORDER,
            "physics.tick_alpha",
            move |ctx| {
                if let Ok(mut world) = world.lock() {
                    publish_tick_alpha(&mut world, ctx.clock.alpha(), 0, 0);
                }
            },
        );
    }
}
