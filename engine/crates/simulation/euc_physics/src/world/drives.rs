//! Joint drives (PHYS-12b): the spring motors of a ball joint, turned toward a relative rotation.
//! [`crate::RagdollDesc`]'s drives are the only caller.
//!
//! The drive is part of the backend's joint, so a full snapshot restores it and it goes with the
//! joint when seams move it to another region.

use euc_math::det;

use super::*;
use crate::convert::rot;

/// A damped spring toward `target`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct JointDrive {
    /// Body B's rotation in body A's space; a unit quaternion.
    pub(crate) target: Quat,
    /// Newton metres per radian.
    pub(crate) stiffness: f32,
    /// Newton metres per radian per second.
    pub(crate) damping: f32,
}

const AXES: [rp::JointAxis; 3] = [
    rp::JointAxis::AngX,
    rp::JointAxis::AngY,
    rp::JointAxis::AngZ,
];

/// The vector part of `turn`, taken the short way round, moved into the joint's angle limits so
/// the springs never push against them.
///
/// The backend's limits bound each axis' angle, twice the arctangent of its component over `w`,
/// so in those ratios the limits are a box.
fn within_limits(joint: &rp::GenericJoint, turn: rapier3d::math::Rotation) -> [f32; 3] {
    let sign = if turn.w < 0.0 { -1.0 } else { 1.0 };
    let w = (sign * turn.w).max(1e-6);
    let mut ratios = [turn.x, turn.y, turn.z].map(|v| sign * v / w);
    for (axis, r) in AXES.into_iter().zip(&mut ratios) {
        let Some(l) = joint.limits(axis) else {
            continue;
        };
        // Half a turn or more either way is no limit.
        if l.max < std::f32::consts::PI {
            *r = r.min(det::tan(l.max * 0.5));
        }
        if l.min > -std::f32::consts::PI {
            *r = r.max(det::tan(l.min * 0.5));
        }
    }
    let n = (1.0 + ratios.iter().map(|r| r * r).sum::<f32>()).sqrt();
    ratios.map(|r| r / n)
}

impl PhysicsWorld {
    /// Sets or, with `None`, turns off the drive of a ball joint. Returns whether anything
    /// changed. Wakes nothing.
    pub(crate) fn set_joint_drive(
        &mut self,
        joint: JointHandle,
        drive: Option<JointDrive>,
    ) -> Result<bool, PhysicsError> {
        let stale = PhysicsError::StaleHandle(joint.to_bits());
        if let Some(g) = self.grid.as_deref_mut() {
            let route = g
                .maps
                .joints
                .get(joint.index(), joint.generation())
                .ok_or(stale)?;
            return g
                .region_mut(route.region)
                .set_joint_drive(route.inner, drive);
        }
        if !self.state.joint_meta.contains_key(&joint) {
            return Err(stale);
        }
        let joints = &mut self.state.impulse_joints;
        let Some(old) = joints.get(raw_joint(joint)).map(|j| j.data) else {
            return Err(stale);
        };
        let mut new = old;
        match drive {
            Some(d) => {
                let turn = within_limits(
                    &old,
                    old.local_frame1.rotation.inverse() * rot(d.target) * old.local_frame2.rotation,
                );
                // The backend measures each axis as twice the arcsine of that component of the
                // turn from frame A to frame B, taken the short way round. The target in the
                // same measure makes the three springs rest together exactly at `target`.
                for (axis, part) in AXES.into_iter().zip(turn) {
                    let angle = 2.0 * det::asin(part.clamp(-1.0, 1.0));
                    new.set_motor_model(axis, rp::MotorModel::ForceBased);
                    new.set_motor_position(axis, angle, d.stiffness, d.damping);
                }
            }
            None => {
                for axis in AXES {
                    new.motor_axes.remove(axis.into());
                    new.motors[axis as usize] = rp::JointMotor::default();
                }
            }
        }
        // Compared without the impulse, which the solver writes.
        let same = old.motor_axes == new.motor_axes
            && old.motors.iter().zip(&new.motors).all(|(a, b)| {
                rp::JointMotor {
                    impulse: b.impulse,
                    ..*a
                } == *b
            });
        if same {
            return Ok(false);
        }
        if let Some(j) = joints.get_mut(raw_joint(joint), false) {
            j.data = new;
        }
        Ok(true)
    }
}
