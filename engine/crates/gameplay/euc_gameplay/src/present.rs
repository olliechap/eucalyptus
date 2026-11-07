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
//! and writes only [`CameraRig`] and [`CameraView`](crate::camera::CameraView), which no
//! simulation system reads; the tick's `PawnInput` keeps the view the tick used, so hit-scan and
//! movement never see the latched angles until input folds them into the next tick's frame.

use euc_ecs::{Entity, Resource, World};
use euc_input::LatchedView;

use crate::camera::CameraRig;
use crate::plugin::frame_rig;

/// When the camera rigs run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraPresentation {
    /// `gameplay.camera` moves every rig on the fixed tick (the default).
    #[default]
    Tick,
    /// The game calls [`present_cameras`] each frame; `gameplay.camera` does nothing.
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
    if world
        .resource::<CameraPresentation>()
        .copied()
        .unwrap_or_default()
        != CameraPresentation::Frame
    {
        return;
    }
    let dt = if frame_dt.is_finite() {
        frame_dt.max(0.0)
    } else {
        0.0
    };
    crate::shake::advance_clock(world, dt);
    let mut rigs = world.entities_with::<CameraRig>();
    rigs.sort_by_key(|e| e.to_bits());
    for e in rigs {
        let look = latched
            .filter(|(rig, _)| *rig == e)
            .map(|(_, l)| (l.view.yaw, l.view.pitch));
        frame_rig(world, e, look, dt);
    }
}
