//! Joint drives (PHYS-12b, PHYS-11b): the springs and motors of the ways that a joint leaves free, and the joint whose ways are
//! each given by themselves.
//!
//! The drive is part of the backend's joint, so a full snapshot restores it and it goes with the
//! joint when seams move it to another region.

use euc_math::det;

use super::*;
use crate::convert::{mquat, rot};
use crate::types::{finite_vec, unit_quat, AxisDrive, AxisMotion, D6Desc};

const LINEAR: [rp::JointAxis; 3] = [
    rp::JointAxis::LinX,
    rp::JointAxis::LinY,
    rp::JointAxis::LinZ,
];

const AXES: [rp::JointAxis; 3] = [
    rp::JointAxis::AngX,
    rp::JointAxis::AngY,
    rp::JointAxis::AngZ,
];

pub(super) fn limits_ok(l: [f32; 2]) -> Result<[f32; 2], PhysicsError> {
    if l[0].is_finite() && l[1].is_finite() && l[0] <= l[1] {
        Ok(l)
    } else {
        Err(PhysicsError::InvalidJoint(format!("limits are {l:?}")))
    }
}

/// The backend's joint for a D6 without its frames and its drive, or why it is refused.
pub(super) fn six_ways(d6: &D6Desc) -> Result<rp::GenericJoint, PhysicsError> {
    let mut joint = rp::GenericJoint::default();
    let ways = LINEAR.into_iter().zip(&d6.linear);
    for (axis, motion) in ways.chain(AXES.into_iter().zip(&d6.angular)) {
        match *motion {
            AxisMotion::Free => {}
            AxisMotion::Locked => {
                joint.lock_axes(axis.into());
            }
            AxisMotion::Limited {
                lo,
                hi,
                stiffness_hz,
                damping,
            } => {
                let at_least_0 = |v: f32| v.is_finite() && v >= 0.0;
                if !at_least_0(stiffness_hz) || !at_least_0(damping) {
                    return Err(PhysicsError::InvalidJoint(format!(
                        "a limit's spring is {stiffness_hz} Hz damped by {damping}"
                    )));
                }
                joint.set_limits(axis, limits_ok([lo, hi])?);
            }
        }
    }
    Ok(joint)
}

/// The springs past the ends of a D6's ways.
pub(super) fn springs(d6: &D6Desc) -> [Option<[f32; 2]>; 6] {
    let [x, y, z] = d6.linear;
    let [u, v, w] = d6.angular;
    [x, y, z, u, v, w].map(|motion| match motion {
        AxisMotion::Limited {
            stiffness_hz,
            damping,
            ..
        } if stiffness_hz > 0.0 => Some([stiffness_hz, damping]),
        _ => None,
    })
}

/// `drive` with a rotation of length 1, or why it is refused.
pub(super) fn check(drive: &JointDrive) -> Result<JointDrive, PhysicsError> {
    finite_vec("drive.position", drive.position)?;
    let rotation = unit_quat("drive.rotation", drive.rotation)?;
    finite_vec("drive.linear_velocity", drive.linear_velocity)?;
    finite_vec("drive.angular_velocity", drive.angular_velocity)?;
    for way in drive.linear.iter().chain(&drive.angular) {
        let at_least_0 = |v: f32| v.is_finite() && v >= 0.0;
        let is_pushing = way.max_force.is_none_or(|v| v.is_finite() && v > 0.0);
        if !(at_least_0(way.stiffness) && at_least_0(way.damping) && is_pushing) {
            return Err(PhysicsError::InvalidJoint(format!("a drive is {way:?}")));
        }
    }
    Ok(JointDrive { rotation, ..*drive })
}

/// Gives `joint` a drive that was checked, or takes its drive away.
pub(super) fn set(joint: &mut rp::GenericJoint, drive: Option<&JointDrive>) {
    for axis in LINEAR.into_iter().chain(AXES) {
        joint.motor_axes.remove(axis.into());
        joint.motors[axis as usize] = rp::JointMotor::default();
    }
    let Some(d) = drive else {
        return;
    };
    let each = |v: Vec3| [v.x, v.y, v.z];
    let [to, speed, whirl] = [d.position, d.linear_velocity, d.angular_velocity].map(each);
    for (i, axis) in LINEAR.into_iter().enumerate() {
        let to = match joint.limits(axis) {
            Some(l) => to[i].max(l.min).min(l.max),
            None => to[i],
        };
        push(joint, axis, to, speed[i], &d.linear[i]);
    }
    // The backend measures each axis as twice the arcsine of that component of the
    // turn from frame A to frame B, taken the short way round. The target in the
    // same measure makes the three springs rest together exactly at it.
    let parts = within_limits(joint, rot(d.rotation));
    for (i, axis) in AXES.into_iter().enumerate() {
        let to = 2.0 * det::asin(parts[i].clamp(-1.0, 1.0));
        push(joint, axis, to, whirl[i], &d.angular[i]);
    }
}

fn push(joint: &mut rp::GenericJoint, axis: rp::JointAxis, to: f32, speed: f32, by: &AxisDrive) {
    let is_none = by.stiffness == 0.0 && by.damping == 0.0;
    if is_none || joint.locked_axes.contains(axis.into()) {
        return;
    }
    joint.set_motor_model(axis, rp::MotorModel::ForceBased);
    joint.set_motor(axis, to, speed, by.stiffness, by.damping);
    if let Some(most) = by.max_force {
        joint.set_motor_max_force(axis, most);
    }
}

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
    /// Gives a [`JointKind::D6`] or a ball joint new springs and motors, or with `None` takes them away. Its bodies wake if that
    /// changes anything. An actuator is moved so, by a new target each tick.
    ///
    /// The same drive again wakes nothing, so what a slow motor turns may fall asleep: see [`AxisDrive`].
    ///
    /// A full snapshot keeps the drive. A body-state snapshot does not: give it again for each re-simulated tick, as with any input.
    pub fn set_joint_drive(
        &mut self,
        joint: JointHandle,
        drive: Option<&JointDrive>,
    ) -> Result<(), PhysicsError> {
        let drive = drive.map(check).transpose()?;
        if self.drive_joint(joint, drive.as_ref(), false)? {
            self.wake_joined(joint)?;
        }
        Ok(())
    }

    fn wake_joined(&mut self, joint: JointHandle) -> Result<(), PhysicsError> {
        if let Some(g) = self.grid.as_deref_mut() {
            let route = g.maps.joints.get(joint.index(), joint.generation());
            let route = route.ok_or(PhysicsError::StaleHandle(joint.to_bits()))?;
            return g.region_mut(route.region).wake_joined(route.inner);
        }
        let joined = self.state.impulse_joints.get(raw_joint(joint));
        for h in joined.iter().flat_map(|j| [j.body1(), j.body2()]) {
            if let Some(rb) = self.state.bodies.get_mut(h) {
                rb.wake_up(true);
            }
        }
        Ok(())
    }

    /// The same without waking anything, for a drive that was checked. Returns whether anything changed. With `of_bodies` its rotation
    /// is that of body B in body A's space.
    pub(crate) fn drive_joint(
        &mut self,
        joint: JointHandle,
        drive: Option<&JointDrive>,
        of_bodies: bool,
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
                .drive_joint(route.inner, drive, of_bodies);
        }
        let Some(meta) = self.state.joint_meta.get(&joint) else {
            return Err(stale);
        };
        if !meta.is_driven {
            return Err(PhysicsError::InvalidJoint(
                "only ball joints and D6 joints take a drive".into(),
            ));
        }
        let joints = &mut self.state.impulse_joints;
        let Some(old) = joints.get(raw_joint(joint)).map(|j| j.data) else {
            return Err(stale);
        };
        let mut new = old;
        let drive = drive.map(|d| match of_bodies {
            true => JointDrive {
                rotation: mquat(
                    old.local_frame1.rotation.inverse()
                        * rot(d.rotation)
                        * old.local_frame2.rotation,
                ),
                ..*d
            },
            false => *d,
        });
        set(&mut new, drive.as_ref());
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
            j.data = rp::GenericJoint {
                user_data: j.data.user_data,
                ..new
            };
        }
        Ok(true)
    }
}
