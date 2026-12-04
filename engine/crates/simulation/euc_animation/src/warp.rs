//! Warp targets (ANIM-09): a root-motion montage bent so the character ends a window of its
//! clip at a world-space position and, optionally, facing. A vault lands on the far side of an
//! obstacle whatever its depth; a door montage starts at the handle.
//!
//! The warp is a closed loop. Each tick it maps what is left of the authored motion (this
//! tick's delta, then the clip's root motion to the window's end) onto what is left to the
//! target, measured from where the character stands now, and keeps this tick's part of it. The
//! window's last tick has nothing left after it, so it lands on the target exactly, whatever
//! earlier ticks did. Horizontally the authored path is turned and scaled uniformly, which
//! keeps its shape; height and yaw take a share of the difference by time.
//!
//! [`warp_delta`] is the pure step. `anim.evaluate` applies a [`MotionWarp`] on an entity
//! after evaluating it, with the target in the entity's model frame
//! ([`AnimGraphInstance::warp_root_motion`]). New transcendentals go through `euc_math::det`.

use euc_ecs::Component;
use euc_math::{det, Quat, Vec3, WorldPos};

use crate::clip::RootMotionDelta;
use crate::math::wrap_angle;
use crate::pose::Placement;
use crate::AnimGraphInstance;

/// Where a warp ends: a world position for the entity (its feet), and the entity's facing as a
/// yaw about +Y in radians (as `Quat::from_axis_angle(Vec3::UP, yaw)`), or `None` to leave
/// the facing to the clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WarpTarget {
    pub position: WorldPos,
    pub yaw: Option<f32>,
}

impl WarpTarget {
    /// The target in the frame of `placement` (an entity's [`crate::placement_of`], or one built
    /// from a predicted pawn's mirror): its position in model space, and the turn left to the
    /// target facing given the entity's own `entity_yaw`.
    pub fn in_frame(&self, placement: Placement, entity_yaw: f32) -> (Vec3, Option<f32>) {
        (
            placement.to_model(self.position),
            self.yaw.map(|y| wrap_angle(y - entity_yaw)),
        )
    }
}

/// One tick of a warp with its target already in the entity's model frame and its montage
/// named by index in the graph (ANIM-26): what
/// [`AnimGraphInstance::advance_logic_warped`] takes, so a predicted step names no montage by
/// string and allocates nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WarpStep {
    /// The montage's index in the graph (`BoundGraph::montage_index`).
    pub montage: u16,
    /// Clip seconds, as [`MotionWarp::window_s`].
    pub window_s: [f32; 2],
    /// Where the entity must end, in its model frame at the tick's start.
    pub target: Vec3,
    /// The turn left to make, radians, or `None`.
    pub target_yaw: Option<f32>,
    /// As [`MotionWarp::max_scale`].
    pub max_scale: f32,
}

impl WarpStep {
    /// The montage is no longer playing, or its clip time has passed the window, as
    /// [`MotionWarp::is_done`].
    pub fn is_done(&self, instance: &AnimGraphInstance) -> bool {
        instance
            .montage_time_of(self.montage)
            .is_none_or(|t| t >= self.window_s[1])
    }
}

/// Warps the root motion of a montage on this entity over a window of its clip.
///
/// Gameplay inserts it with the montage and removes it when [`Self::is_done`]. A window should
/// sit inside one run of sections: section jumps inside it are not followed when the clip's
/// remaining motion is measured (the loop still lands on the target).
#[derive(Clone, Debug, PartialEq)]
pub struct MotionWarp {
    /// The montage, by name, whose clip time the window is in.
    pub montage: String,
    /// Clip seconds: the warp starts at the first and lands at the second.
    pub window_s: [f32; 2],
    pub target: WarpTarget,
    /// Most the horizontal path is stretched, and `1 / max_scale` most it is shrunk; beyond it
    /// the rest is added by time. 4 by default.
    pub max_scale: f32,
}

impl Component for MotionWarp {}

impl MotionWarp {
    pub fn new(montage: impl Into<String>, window_s: [f32; 2], target: WarpTarget) -> Self {
        Self {
            montage: montage.into(),
            window_s,
            target,
            max_scale: 4.0,
        }
    }

    /// The montage is no longer playing, or its clip time has passed the window.
    pub fn is_done(&self, instance: &AnimGraphInstance) -> bool {
        instance
            .montage_time(&self.montage)
            .is_none_or(|t| t >= self.window_s[1])
    }

    /// The target in the frame of `placement` (an entity's [`crate::placement_of`]): its
    /// position in model space, and the turn left to the target facing given the entity's own
    /// `entity_yaw`.
    pub fn in_frame(&self, placement: Placement, entity_yaw: f32) -> (Vec3, Option<f32>) {
        self.target.in_frame(placement, entity_yaw)
    }
}

/// The twist of `q` about +Y, in radians, through `det::atan2`.
pub(crate) fn det_yaw(q: Quat) -> f32 {
    if q.y.abs() < 1e-12 && q.w.abs() < 1e-12 {
        return 0.0;
    }
    2.0 * det::atan2(q.y, q.w)
}

/// One tick of a warp. `tick` is this tick's authored delta and `rest` the authored delta from
/// the tick's end to the window's end (in the frame the tick ends in, as [`RootMotionDelta::then`]
/// takes it); `target` is where the entity must end, in its current model frame, and
/// `target_yaw` the turn left to make; `share` is the part of the window's remaining time this
/// tick covers, 1 on its last tick.
pub fn warp_delta(
    tick: RootMotionDelta,
    rest: RootMotionDelta,
    target: Vec3,
    target_yaw: Option<f32>,
    share: f32,
    max_scale: f32,
) -> RootMotionDelta {
    let share = if share.is_finite() {
        share.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let all = tick.then(&rest);
    let a = all.translation();
    let d = tick.translation();
    // Height: this tick's share of what the authored path misses by.
    let y = d.y + (target.y - a.y) * share;
    // Level: the turn and uniform scale that take the remaining path onto the target, applied
    // to this tick's part. Complex numbers in (x, z).
    let (ax, az) = (a.x, a.z);
    let (tx, tz) = (target.x, target.z);
    let a2 = ax * ax + az * az;
    let (x, z) = if a2 >= 1e-4 {
        // m = t / a
        let mut mr = (tx * ax + tz * az) / a2;
        let mut mi = (tz * ax - tx * az) / a2;
        let s = (mr * mr + mi * mi).sqrt();
        let max = if max_scale.is_finite() && max_scale >= 1.0 {
            max_scale
        } else {
            1.0
        };
        let clamped = s.clamp(1.0 / max, max);
        if s > 0.0 && clamped != s {
            mr *= clamped / s;
            mi *= clamped / s;
        }
        let (mx, mz) = (mr * ax - mi * az, mr * az + mi * ax);
        (
            mr * d.x - mi * d.z + (tx - mx) * share,
            mr * d.z + mi * d.x + (tz - mz) * share,
        )
    } else {
        (d.x + (tx - ax) * share, d.z + (tz - az) * share)
    };
    let yaw = match target_yaw {
        Some(t) => tick.yaw_rad + wrap_angle(t - all.yaw_rad) * share,
        None => tick.yaw_rad,
    };
    let out = RootMotionDelta {
        translation_m: [x, y, z],
        yaw_rad: yaw,
    };
    if out.translation_m.iter().all(|v| v.is_finite()) && out.yaw_rad.is_finite() {
        out
    } else {
        tick
    }
}
