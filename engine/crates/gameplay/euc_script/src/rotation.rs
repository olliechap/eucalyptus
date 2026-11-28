//! The rotation and transform arithmetic the core nodes run (SCRIPT-20).
//!
//! `euc_math` has no quaternion product, Euler constructor or transform composition yet, so
//! they are here, in one place, for the graph nodes. Every angle goes through
//! [`Quat::from_axis_angle`], whose sine and cosine are `euc_math::det`'s, and slerp is
//! [`Quat::slerp`], so in strict mode a graph's rotations are the same bits on every platform.
//! The rest is `+ - * /` and `sqrt`, which IEEE fixes.

use euc_math::{Quat, Transform, Vec3};

/// The Hamilton product `a * b`: the rotation `b`, then `a`. Not renormalised: the product of
/// two unit quaternions is one, up to rounding.
pub(crate) fn mul(a: Quat, b: Quat) -> Quat {
    Quat {
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
}

/// `q` scaled to unit length; the identity when it has no length or is not finite.
pub(crate) fn normalize(q: Quat) -> Quat {
    let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if len > 0.0 && len.is_finite() {
        Quat {
            x: q.x / len,
            y: q.y / len,
            z: q.z / len,
            w: q.w / len,
        }
    } else {
        Quat::IDENTITY
    }
}

/// The rotation of `degrees` about `axis`; the identity for a zero or non-finite axis, where
/// `Quat::from_axis_angle` would give a quaternion that is not a unit one.
pub(crate) fn from_axis_degrees(axis: Vec3, degrees: f32) -> Quat {
    let len = axis.length();
    if !(len > 0.0 && len.is_finite() && degrees.is_finite()) {
        return Quat::IDENTITY;
    }
    Quat::from_axis_angle(axis, degrees.to_radians())
}

/// The rotation of Euler angles in degrees: `x` pitch about +X, `y` yaw about +Y, `z` roll about
/// +Z, applied roll first, then pitch, then yaw (`yaw * pitch * roll`), so yaw turns about the
/// world's up axis and the result is the yaw, pitch and roll a character controller or camera
/// reads.
pub(crate) fn from_euler_degrees(degrees: Vec3) -> Quat {
    let yaw = from_axis_degrees(Vec3::new(0.0, 1.0, 0.0), degrees.y);
    let pitch = from_axis_degrees(Vec3::new(1.0, 0.0, 0.0), degrees.x);
    let roll = from_axis_degrees(Vec3::new(0.0, 0.0, 1.0), degrees.z);
    mul(mul(yaw, pitch), roll)
}

/// `parent * child`: the child's transform expressed in the parent's space. Translation is the
/// parent's `transform_point` of the child's, rotation the product, scale the per-axis product
/// (exact for uniform scale; under a rotated non-uniform scale it is the usual TRS
/// approximation, since a shear has no TRS form).
pub(crate) fn transform_mul(parent: &Transform, child: &Transform) -> Transform {
    Transform {
        translation: parent.transform_point(child.translation),
        rotation: mul(parent.rotation, child.rotation),
        scale: Vec3::new(
            parent.scale.x * child.scale.x,
            parent.scale.y * child.scale.y,
            parent.scale.z * child.scale.z,
        ),
    }
}
