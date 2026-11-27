//! Per-frame camera presentation (GAME-24).
//!
//! By default the `gameplay.camera` system moves each [`CameraRig`] once per fixed tick. A game
//! that renders faster than it ticks puts [`CameraPresentation::Frame`] in the world and calls
//! [`present_cameras`] once per rendered frame: the rigs then run their lag and collision
//! pull-in at the frame's `dt`, and the local player's rig looks along input's latched view
//! (input spec item 11) instead of the last tick's.
//!
//! Where to call it: no kernel phase sits between `LateLatch` and `Extract`, and `InputPlugin`'s
//! `input.late_latch` callback keeps the view in the runtime rather than returning it. So the game
//! registers its own `FramePhase::LateLatch` callback with an order above 0 (it then runs after
//! `input.late_latch` and before `Extract`), reaches its world the way its tick callback does,
//! reads the view with `runtime.look.as_ref().map(LookLatch::latched)`, names the rig of the
//! controller that `LookLatch::player` drives, and passes the frame's unscaled
//! `ctx.frame.dt as f32` (it is an `f64`).
//!
//! Presentation is cosmetic. It reads the pawns, their aim rigs and the physics query snapshot,
//! and writes only [`CameraRig`], [`CameraView`](crate::camera::CameraView) and, in a world
//! that opts in with a [`CameraLodViewer`](crate::CameraLodViewer), animation's `AnimLodViewer`
//! (ANIM-18). No simulation system reads the first two. The viewer changes only how often a
//! character's graph runs, and only a networked client opts in, where the characters it can
//! slow make no root motion and the predicted pawn is pinned at Full; under `Frame` it follows
//! the frame rate, which is cosmetic for the same reason. The tick's `PawnInput` keeps the view the tick used, so hit-scan and
//! movement never see the latched angles until input folds them into the next tick's frame.

//!
//! # Between ticks (GAME-28)
//!
//! Where the world draws between ticks (REND-17's `TickAlpha`), a rig frames its pawn at the
//! drawn position, and the pawn's crouch drop, aim blend and shoulder side are blended from
//! the values [`record_presentation`] kept as the tick began, so nothing in the view steps at
//! the tick rate. The record must run before anything in the tick changes a pawn, and on a
//! networked client netcode's prediction steps the local pawn in its kernel `Tick` callback,
//! before the world's schedule. So the record is a kernel `Tick` callback at
//! [`RECORD_PRESENTATION_ORDER`], just after physics' own record, never a schedule system;
//! a world stepped by hand calls [`record_presentation`] right after
//! `euc_physics::TickRecorder::record`. A teleport (`PreviousTransform::snap`, which a respawn
//! calls) and a change of the rig's target cut the rig instead of blending.
//!
//! [`PreviousAimPose`] and the rig's last target are sparse, never reflected and never
//! replicated: they are in no snapshot and no state hash, and only the camera reads them
//! (`frame_rig` and [`camera_follow_pose`]); [`reticle`] reads neither. After a change of
//! target the rig frames the tick's values until the next record. Shots, hit claims and lag compensation use `eye_of`, `PawnInput` and
//! the simulated world, never anything here.

use euc_ecs::{Component, Entity, QueryState, Resource, With, World};
use euc_input::LatchedView;
use euc_physics::PhysicsWorld;

use crate::camera::CameraRig;
use crate::plugin::{follow_pose, frame_rig};
use crate::{eye_of, look_dir, solve_aim, AimRig, AimSolve, AimStance, CharacterMovement};
use crate::{PawnInput, PlayerController};

/// The order of the kernel `Tick` callback that calls [`record_presentation`]: right after
/// physics records the previous poses, and before netcode's prediction (which
/// `euc_gameplay_net` asserts at compile time).
pub const RECORD_PRESENTATION_ORDER: i32 = euc_physics::RECORD_PREVIOUS_ORDER + 1;

const PREVIOUS_AIM_NAME: &str = "euc_gameplay::PreviousAimPose";
const LAST_TARGET_NAME: &str = "euc_gameplay::CameraLastTarget";

/// On a pawn a camera rig follows: what its camera pose is built from besides its position, as
/// the current tick began. Cosmetic: see the module docs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviousAimPose {
    /// How far the eye and pivot were lowered by a crouch, metres.
    pub drop_m: f32,
    /// [`AimStance::aim_blend`].
    pub aim_blend: f32,
    /// [`AimStance::side`].
    pub side: f32,
}

impl Component for PreviousAimPose {}

impl PreviousAimPose {
    /// The values a pawn has now.
    pub(crate) fn of(rig: &AimRig, stance: &AimStance, crouched: bool) -> Self {
        Self {
            drop_m: if crouched { rig.crouch_drop } else { 0.0 },
            aim_blend: stance.aim_blend,
            side: stance.side,
        }
    }
}

/// On a rig: the entity it framed on its last frame, to cut when that changes, and whether it
/// changed since the tick's record: the new target's [`PreviousAimPose`] may be as old as the
/// last time a rig followed it, so the rig frames the tick's values until the next record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CameraLastTarget {
    target: Entity,
    changed: bool,
}

impl Component for CameraLastTarget {}

/// Registers the two cosmetic components sparse. Storage is fixed at a type's first
/// registration or insert, so every path that may insert one calls this first.
fn register_presentation(world: &mut World) {
    world.register_component::<PreviousAimPose>(PREVIOUS_AIM_NAME, true);
    world.register_component::<CameraLastTarget>(LAST_TARGET_NAME, true);
}

/// The entity the rig framed on its last frame, and whether that was a change of target since
/// the tick's record.
pub(crate) fn last_target(world: &World, rig: Entity) -> Option<(Entity, bool)> {
    world
        .get::<CameraLastTarget>(rig)
        .map(|last| (last.target, last.changed))
}

pub(crate) fn remember_target(world: &mut World, rig: Entity, target: Entity) {
    let last = last_target(world, rig);
    if last.map(|(last, _)| last) != Some(target) {
        register_presentation(world);
        // A rig's first target is not a change.
        let changed = last.is_some();
        let _ = world.insert(rig, CameraLastTarget { target, changed });
    }
}

fn target_of(world: &World, rig: Entity) -> Option<Entity> {
    let target = world.get::<CameraRig>(rig)?.target;
    Some(
        target
            .or_else(|| world.get::<PlayerController>(rig).and_then(|c| c.pawn))
            .unwrap_or(rig),
    )
}

/// Keeps, for every pawn a rig follows, the crouch drop, aim blend and shoulder side it has as
/// the tick begins. Call it as a tick begins, before anything changes a pawn: from a kernel
/// `Tick` callback at [`RECORD_PRESENTATION_ORDER`]
/// (the frame presentation plugin of GAME-29 registers it), or by hand right
/// after `euc_physics::TickRecorder::record`. Never from the world's schedule: a client's
/// predicted pawn has already stepped by then. A world that never calls it frames every tick's
/// own values, as before.
pub fn record_presentation(world: &mut World) {
    PresentationRecorder::default().record(world);
}

/// [`record_presentation`] with its query and scratch kept across ticks, so a steady tick
/// allocates nothing. The frame presentation plugin keeps one.
#[derive(Default)]
pub struct PresentationRecorder {
    rigs: Option<QueryState<Entity, With<CameraRig>>>,
    found: Vec<Entity>,
    registered: bool,
}

impl std::fmt::Debug for PresentationRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PresentationRecorder")
            .finish_non_exhaustive()
    }
}

impl PresentationRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// What [`record_presentation`] does.
    pub fn record(&mut self, world: &mut World) {
        let rigs = self.rigs.get_or_insert_with(|| QueryState::new(world));
        self.found.clear();
        self.found.extend(rigs.iter(world));
        if self.found.is_empty() {
            return;
        }
        self.found.sort_unstable_by_key(|e| e.to_bits());
        if !self.registered {
            register_presentation(world);
            self.registered = true;
        }
        for &rig in &self.found {
            let Some(target) = target_of(world, rig) else {
                continue;
            };
            let aim_rig = world.get::<AimRig>(target).copied().unwrap_or_default();
            let stance = world.get::<AimStance>(target).copied().unwrap_or_default();
            let crouched = world
                .get::<CharacterMovement>(target)
                .is_some_and(|m| m.crouched);
            let now = PreviousAimPose::of(&aim_rig, &stance, crouched);
            if world.get::<PreviousAimPose>(target) != Some(&now) {
                let _ = world.insert(target, now);
            }
            // The record is fresh for whatever the rig follows now: it may blend again.
            if let Some(last) = world.get::<CameraLastTarget>(rig).copied()
                && last.changed
            {
                let _ = world.insert(
                    rig,
                    CameraLastTarget {
                        changed: false,
                        ..last
                    },
                );
            }
        }
    }
}

/// Where the cosmetic third-person reticle points for the rig on `rig`: the aim solved from
/// its pawn's simulated eye along `latched` (the look the camera uses this frame), or along the
/// pawn's tick view without one. `None` for a pawn with no [`AimRig`] or no transform.
///
/// It reads only: it inserts nothing and sends nothing. A HUD projects
/// [`AimSolve::target`] through the frame's `CameraView`. The eye is the simulated one and the
/// camera lags it by up to a tick of motion, so at short range the projected point moves off
/// the screen centre by that parallax. Shots and hit claims never use this: they are solved on
/// the tick from `PawnInput`.
pub fn reticle(world: &World, rig: Entity, latched: Option<&LatchedView>) -> Option<AimSolve> {
    let target = target_of(world, rig)?;
    let (yaw, pitch) = match latched {
        Some(latched) => (latched.view.yaw, latched.view.pitch),
        None => {
            let intent = world.get::<PawnInput>(target)?.0;
            (intent.look_yaw, intent.look_pitch)
        }
    };
    solve_aim(world, target, look_dir(yaw, pitch), eye_of(world, target)?)
}

/// The pose the rig on `rig` frames this frame, looking along `look` (yaw, pitch) or its pawn's
/// tick view: for tests and tools. `None` without a physics world, a rig or a target.
pub fn camera_follow_pose(
    world: &World,
    rig: Entity,
    look: Option<(f32, f32)>,
) -> Option<crate::camera::CameraPose> {
    let query = world.resource::<PhysicsWorld>()?.query();
    let state = world.get::<CameraRig>(rig)?;
    follow_pose(world, &query, state, rig, look).map(|follow| follow.pose)
}

/// When the camera rigs run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraPresentation {
    /// `gameplay.camera` moves every rig on the fixed tick (the default).
    #[default]
    Tick,
    /// [`present_cameras`] runs each frame, from the engine's
    /// [`FramePresentationPlugin`](crate::FramePresentationPlugin) or from the game;
    /// `gameplay.camera` moves no rig.
    Frame,
}

impl Resource for CameraPresentation {}

/// Moves every [`CameraRig`] by one rendered frame of `frame_dt` seconds and writes its
/// [`CameraView`](crate::camera::CameraView), in entity order. `latched` names the rig the local
/// player looks through and the view input latched for it this frame (`LookLatch::latched`);
/// that rig looks along the latched yaw and pitch, and every other rig along its pawn's tick view.
///
/// Does nothing unless [`CameraPresentation::Frame`] is in the world, so a game cannot move the
/// rigs twice, once per tick and once per frame. A frame time of 0 (or a NaN, infinite or
/// negative one) holds the rotation lag where it is. Each call advances the
/// [`CameraClock`](crate::CameraClock) shakes run on by `frame_dt`. A frame with no physics world does nothing.
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
pub fn present_cameras(world: &mut World, frame_dt: f32, latched: Option<(Entity, &LatchedView)>) {
    if !presents_frames(world) {
        return;
    }
    let mut rigs = world.entities_with::<CameraRig>();
    rigs.sort_by_key(|e| e.to_bits());
    present_rigs(world, &rigs, frame_dt, latched);
    crate::anim_lod::ViewerWriter::default().write(world);
}

/// [`present_cameras`] over `rigs`, every camera rig in entity order, after the mode check:
/// [`FramePresenter`](crate::FramePresenter) passes the rigs its cached query found.
pub(crate) fn present_rigs(
    world: &mut World,
    rigs: &[Entity],
    frame_dt: f32,
    latched: Option<(Entity, &LatchedView)>,
) {
    let dt = if frame_dt.is_finite() {
        frame_dt.max(0.0)
    } else {
        0.0
    };
    crate::frame_plugin::note_present(world);
    crate::shake::advance_clock(world, dt);
    for &e in rigs {
        let look = latched
            .filter(|(rig, _)| *rig == e)
            .map(|(_, l)| (l.view.yaw, l.view.pitch));
        frame_rig(world, e, look, dt);
    }
    // The active view after the rigs it may draw from (GAME-23).
    euc_gameplay_camera::resolve_views(world);
}

/// Whether `world` presents per frame.
pub(crate) fn presents_frames(world: &World) -> bool {
    world
        .resource::<CameraPresentation>()
        .copied()
        .unwrap_or_default()
        == CameraPresentation::Frame
}
