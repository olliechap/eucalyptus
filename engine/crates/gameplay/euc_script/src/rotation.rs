//! The degree-based rotation helpers the core nodes run (SCRIPT-20, MATH-15).
//!
//! The arithmetic is `euc_math`'s: the quaternion product (`Quat * Quat`), Euler angles
//! ([`Quat::from_euler`] and [`Quat::to_euler`]), normalising and transform composition
//! (`Transform::mul_transform`), each on `euc_math::det`, so in strict mode a graph's rotations
//! are the same bits on every platform and the same bits gameplay and animation get. What stays
//! here is the graph's own contract: angles in degrees, and the identity in place of a zero
//! axis or a non-finite angle, so a node never makes a quaternion that is not a unit one.

use euc_math::{EulerOrder, Quat, Vec3};

/// The rotation of `degrees` about `axis`; the identity for a zero or non-finite axis, where
/// `Quat::from_axis_angle` would give a quaternion that is not a unit one.
pub(crate) fn from_axis_degrees(axis: Vec3, degrees: f32) -> Quat {
    let len = axis.length();
    if !(len > 0.0 && len.is_finite() && degrees.is_finite()) {
        return Quat::IDENTITY;
    }
    Quat::from_axis_angle(axis, degrees.to_radians())
}

/// A finite angle in degrees to radians; a non-finite one to 0, whose factor in
/// [`Quat::from_euler`] is exactly the identity (what SCRIPT-20's per-axis guard returned).
fn finite_radians(degrees: f32) -> f32 {
    if degrees.is_finite() {
        degrees.to_radians()
    } else {
        0.0
    }
}

/// The rotation of Euler angles in degrees: `x` pitch about +X, `y` yaw about +Y, `z` roll about
/// +Z, applied roll first, then pitch, then yaw (`yaw * pitch * roll`, [`EulerOrder::YXZ`]), so
/// yaw turns about the world's up axis and the result is the yaw, pitch and roll a character
/// controller or camera reads. A non-finite angle counts as 0.
pub(crate) fn from_euler_degrees(degrees: Vec3) -> Quat {
    Quat::from_euler(
        EulerOrder::YAW_PITCH_ROLL,
        finite_radians(degrees.y),
        finite_radians(degrees.x),
        finite_radians(degrees.z),
    )
}

/// The Euler angles in degrees of `rotation`, laid out as [`from_euler_degrees`] reads them:
/// `x` pitch in [-90, 90], `y` yaw and `z` roll in [-180, 180]. Looking straight up or down
/// (gimbal lock) the roll is 0 and the yaw carries the turn.
pub(crate) fn to_euler_degrees(rotation: Quat) -> Vec3 {
    let (yaw, pitch, roll) = rotation.to_euler(EulerOrder::YAW_PITCH_ROLL);
    Vec3::new(pitch.to_degrees(), yaw.to_degrees(), roll.to_degrees())
}
