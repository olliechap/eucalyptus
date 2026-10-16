//! World-space maths in `f64`: vectors, rotations, transforms and rays.
//!
//! Gizmos, placement and the level's transforms work in metres as `f64` (README D11), so a drag
//! 100 km from the origin keeps sub-millimetre precision. Rendering converts to camera-relative
//! `f32` at the edge ([`Vec3d::relative_to`]).

use std::ops::{Add, AddAssign, Mul, Neg, Sub};

use mer_math::{DVec3, Quat, Vec3, WorldPos};

/// A vector in metres, in `f64`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3d {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3d {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);
    pub const ONE: Self = Self::new(1.0, 1.0, 1.0);
    pub const X: Self = Self::new(1.0, 0.0, 0.0);
    pub const Y: Self = Self::new(0.0, 1.0, 0.0);
    pub const Z: Self = Self::new(0.0, 0.0, 1.0);

    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn from_array(a: [f64; 3]) -> Self {
        Self::new(a[0], a[1], a[2])
    }

    pub fn to_array(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }

    pub fn dot(self, o: Self) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }

    pub fn normalize_or_zero(self) -> Self {
        let len = self.length();
        if len > 1e-300 && len.is_finite() {
            self * (1.0 / len)
        } else {
            Self::ZERO
        }
    }

    /// Component-wise product.
    pub fn scale_by(self, o: Self) -> Self {
        Self::new(self.x * o.x, self.y * o.y, self.z * o.z)
    }

    /// Component-wise quotient; a zero divisor gives zero.
    pub fn div_by(self, o: Self) -> Self {
        let d = |a: f64, b: f64| if b.abs() < 1e-300 { 0.0 } else { a / b };
        Self::new(d(self.x, o.x), d(self.y, o.y), d(self.z, o.z))
    }

    pub fn distance(self, o: Self) -> f64 {
        (self - o).length()
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    pub fn max_abs(self) -> f64 {
        self.x.abs().max(self.y.abs()).max(self.z.abs())
    }

    pub fn component(self, axis: usize) -> f64 {
        match axis {
            0 => self.x,
            1 => self.y,
            _ => self.z,
        }
    }

    pub fn with_component(mut self, axis: usize, value: f64) -> Self {
        match axis {
            0 => self.x = value,
            1 => self.y = value,
            _ => self.z = value,
        }
        self
    }

    /// The unit vector along `axis` (0 = X, 1 = Y, 2 = Z).
    pub fn axis(axis: usize) -> Self {
        Self::ZERO.with_component(axis, 1.0)
    }

    pub fn lerp(self, o: Self, t: f64) -> Self {
        self + (o - self) * t
    }

    /// `self - origin` as `f32`, for camera-relative rendering.
    pub fn relative_to(self, origin: Vec3d) -> Vec3 {
        let d = self - origin;
        Vec3::new(d.x as f32, d.y as f32, d.z as f32)
    }

    pub fn to_f32(self) -> Vec3 {
        Vec3::new(self.x as f32, self.y as f32, self.z as f32)
    }

    pub fn from_f32(v: Vec3) -> Self {
        Self::new(f64::from(v.x), f64::from(v.y), f64::from(v.z))
    }

    pub fn to_world(self) -> WorldPos {
        WorldPos(DVec3::new(self.x, self.y, self.z))
    }

    pub fn from_world(p: WorldPos) -> Self {
        Self::new(p.0.x, p.0.y, p.0.z)
    }

    /// Any unit vector at right angles to this one.
    pub fn any_orthogonal(self) -> Self {
        let n = self.normalize_or_zero();
        let other = if n.x.abs() < 0.9 { Self::X } else { Self::Y };
        n.cross(other).normalize_or_zero()
    }
}

impl Add for Vec3d {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl AddAssign for Vec3d {
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}

impl Sub for Vec3d {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f64> for Vec3d {
    type Output = Self;
    fn mul(self, s: f64) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }
}

impl Neg for Vec3d {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

/// A unit quaternion in `f64`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quatd {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

impl Default for Quatd {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Quatd {
    pub const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

    /// A rotation of `radians` about `axis` (right-handed).
    pub fn from_axis_angle(axis: Vec3d, radians: f64) -> Self {
        let a = axis.normalize_or_zero();
        let (s, c) = (radians * 0.5).sin_cos();
        Self {
            x: a.x * s,
            y: a.y * s,
            z: a.z * s,
            w: c,
        }
    }

    /// The shortest rotation turning `from` onto `to`.
    pub fn from_to(from: Vec3d, to: Vec3d) -> Self {
        let a = from.normalize_or_zero();
        let b = to.normalize_or_zero();
        let d = a.dot(b);
        if d >= 1.0 - 1e-15 {
            return Self::IDENTITY;
        }
        if d <= -1.0 + 1e-15 {
            return Self::from_axis_angle(a.any_orthogonal(), std::f64::consts::PI);
        }
        let c = a.cross(b);
        Self {
            x: c.x,
            y: c.y,
            z: c.z,
            w: 1.0 + d,
        }
        .normalize()
    }

    pub fn normalize(self) -> Self {
        let len = (self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w).sqrt();
        if len < 1e-300 || !len.is_finite() {
            return Self::IDENTITY;
        }
        Self {
            x: self.x / len,
            y: self.y / len,
            z: self.z / len,
            w: self.w / len,
        }
    }

    pub fn conjugate(self) -> Self {
        Self {
            x: -self.x,
            y: -self.y,
            z: -self.z,
            w: self.w,
        }
    }

    pub fn rotate(self, v: Vec3d) -> Vec3d {
        let u = Vec3d::new(self.x, self.y, self.z);
        let t = u.cross(v) * 2.0;
        v + t * self.w + u.cross(t)
    }

    pub fn dot(self, o: Self) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z + self.w * o.w
    }

    /// The angle between two rotations, in radians (0 to π).
    pub fn angle_to(self, o: Self) -> f64 {
        let d = self.dot(o).abs().min(1.0);
        2.0 * d.acos()
    }

    /// Rotation from Euler angles in degrees, `[x, y, z]`, applied as yaw (Y), then pitch (X),
    /// then roll (Z): `R = Ry · Rx · Rz`.
    pub fn from_euler_deg(deg: [f64; 3]) -> Self {
        let rx = Self::from_axis_angle(Vec3d::X, deg[0].to_radians());
        let ry = Self::from_axis_angle(Vec3d::Y, deg[1].to_radians());
        let rz = Self::from_axis_angle(Vec3d::Z, deg[2].to_radians());
        (ry * rx * rz).normalize()
    }

    /// Euler angles in degrees, `[x, y, z]`, matching [`Quatd::from_euler_deg`].
    pub fn to_euler_deg(self) -> [f64; 3] {
        let q = self.normalize();
        let (x, y, z, w) = (q.x, q.y, q.z, q.w);
        // Rotation matrix entries for R = Ry · Rx · Rz.
        let m12 = 2.0 * (y * z - w * x);
        let pitch = (-m12).clamp(-1.0, 1.0).asin();
        let (yaw, roll);
        if m12.abs() < 1.0 - 1e-12 {
            let m02 = 2.0 * (x * z + w * y);
            let m22 = 1.0 - 2.0 * (x * x + y * y);
            let m10 = 2.0 * (x * y + w * z);
            let m11 = 1.0 - 2.0 * (x * x + z * z);
            yaw = m02.atan2(m22);
            roll = m10.atan2(m11);
        } else {
            // Gimbal lock: put everything in yaw.
            let m00 = 1.0 - 2.0 * (y * y + z * z);
            let m20 = 2.0 * (x * z - w * y);
            yaw = (-m20).atan2(m00);
            roll = 0.0;
        }
        [pitch.to_degrees(), yaw.to_degrees(), roll.to_degrees()]
    }

    pub fn to_f32(self) -> Quat {
        let q = self.normalize();
        Quat {
            x: q.x as f32,
            y: q.y as f32,
            z: q.z as f32,
            w: q.w as f32,
        }
    }

    pub fn from_f32(q: Quat) -> Self {
        Self {
            x: f64::from(q.x),
            y: f64::from(q.y),
            z: f64::from(q.z),
            w: f64::from(q.w),
        }
        .normalize()
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite() && self.w.is_finite()
    }
}

impl Mul for Quatd {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self {
            w: self.w * o.w - self.x * o.x - self.y * o.y - self.z * o.z,
            x: self.w * o.x + self.x * o.w + self.y * o.z - self.z * o.y,
            y: self.w * o.y - self.x * o.z + self.y * o.w + self.z * o.x,
            z: self.w * o.z + self.x * o.y - self.y * o.x + self.z * o.w,
        }
    }
}

/// Position, rotation and scale. A child's transform is relative to its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xform {
    pub position: Vec3d,
    pub rotation: Quatd,
    pub scale: Vec3d,
}

impl Default for Xform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Xform {
    pub const IDENTITY: Self = Self {
        position: Vec3d::ZERO,
        rotation: Quatd::IDENTITY,
        scale: Vec3d::ONE,
    };

    pub fn at(position: Vec3d) -> Self {
        Self {
            position,
            ..Self::IDENTITY
        }
    }

    pub fn transform_point(&self, p: Vec3d) -> Vec3d {
        self.position + self.rotation.rotate(p.scale_by(self.scale))
    }

    pub fn transform_vector(&self, v: Vec3d) -> Vec3d {
        self.rotation.rotate(v.scale_by(self.scale))
    }

    /// `self` then `local`: the world transform of a child whose local transform is `local`.
    /// Scale composes per axis without shear, as most editors do.
    pub fn compose(&self, local: &Xform) -> Xform {
        Xform {
            position: self.transform_point(local.position),
            rotation: (self.rotation * local.rotation).normalize(),
            scale: self.scale.scale_by(local.scale),
        }
    }

    /// The local transform that gives `world` under this parent: the inverse of
    /// [`Xform::compose`].
    pub fn relative(&self, world: &Xform) -> Xform {
        let inv = self.rotation.conjugate();
        Xform {
            position: inv
                .rotate(world.position - self.position)
                .div_by(self.scale),
            rotation: (inv * world.rotation).normalize(),
            scale: world.scale.div_by(self.scale),
        }
    }

    pub fn is_finite(&self) -> bool {
        self.position.is_finite() && self.rotation.is_finite() && self.scale.is_finite()
    }
}

/// A ray in world space. `dir` is a unit vector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub origin: Vec3d,
    pub dir: Vec3d,
}

impl Ray {
    pub fn new(origin: Vec3d, dir: Vec3d) -> Self {
        Self {
            origin,
            dir: dir.normalize_or_zero(),
        }
    }

    pub fn at(&self, t: f64) -> Vec3d {
        self.origin + self.dir * t
    }

    /// Where the ray meets the plane through `point` with `normal`; `None` when parallel or
    /// behind.
    pub fn plane_hit(&self, point: Vec3d, normal: Vec3d) -> Option<f64> {
        let denom = self.dir.dot(normal);
        if denom.abs() < 1e-12 {
            return None;
        }
        let t = (point - self.origin).dot(normal) / denom;
        (t >= 0.0).then_some(t)
    }

    /// The parameter along the line through `point` with direction `axis` closest to this ray.
    /// `None` when the two are parallel.
    pub fn closest_on_line(&self, point: Vec3d, axis: Vec3d) -> Option<f64> {
        let a = axis.normalize_or_zero();
        let w = point - self.origin;
        let b = a.dot(self.dir);
        let denom = 1.0 - b * b;
        if denom.abs() < 1e-9 {
            return None;
        }
        let d = a.dot(w);
        let e = self.dir.dot(w);
        Some((b * e - d) / denom)
    }

    /// Distance from the ray to a point, and the parameter of the closest point.
    pub fn distance_to_point(&self, p: Vec3d) -> (f64, f64) {
        let t = (p - self.origin).dot(self.dir).max(0.0);
        (self.at(t).distance(p), t)
    }

    /// Entry distance into an oriented box: `half` extents around `xf`'s origin.
    pub fn box_hit(&self, xf: &Xform, half: Vec3d) -> Option<f64> {
        let inv = xf.rotation.conjugate();
        let o = inv.rotate(self.origin - xf.position).div_by(xf.scale);
        let d = inv.rotate(self.dir).div_by(xf.scale);
        let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
        for axis in 0..3 {
            let (oa, da, h) = (o.component(axis), d.component(axis), half.component(axis));
            if da.abs() < 1e-15 {
                if oa.abs() > h {
                    return None;
                }
                continue;
            }
            let (a, b) = ((-h - oa) / da, (h - oa) / da);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
        if t1 < t0.max(0.0) {
            return None;
        }
        Some(t0.max(0.0))
    }
}

/// Rounds `value` to the nearest multiple of `step`; a step of zero or less leaves it.
pub fn snap_to(value: f64, step: f64) -> f64 {
    if step <= 0.0 || !step.is_finite() {
        return value;
    }
    (value / step).round() * step
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn euler_round_trip_and_rotation() {
        for deg in [
            [0.0, 0.0, 0.0],
            [10.0, 20.0, 30.0],
            [-45.0, 170.0, 5.0],
            [89.0, -90.0, 12.0],
        ] {
            let q = Quatd::from_euler_deg(deg);
            let back = Quatd::from_euler_deg(q.to_euler_deg());
            assert!(q.angle_to(back) < 1e-9, "{deg:?}");
        }
        let yaw = Quatd::from_euler_deg([0.0, 90.0, 0.0]);
        let v = yaw.rotate(Vec3d::Z);
        assert!((v.x - 1.0).abs() < 1e-12 && v.z.abs() < 1e-12);
    }

    #[test]
    fn compose_and_relative_are_inverse() {
        let parent = Xform {
            position: Vec3d::new(1.0e5, 3.0, -2.0e4),
            rotation: Quatd::from_euler_deg([10.0, 40.0, -5.0]),
            scale: Vec3d::new(2.0, 2.0, 2.0),
        };
        let local = Xform {
            position: Vec3d::new(0.5, 1.0, 2.0),
            rotation: Quatd::from_euler_deg([0.0, 15.0, 0.0]),
            scale: Vec3d::new(1.0, 3.0, 1.0),
        };
        let world = parent.compose(&local);
        let back = parent.relative(&world);
        assert!(back.position.distance(local.position) < 1e-9);
        assert!(back.rotation.angle_to(local.rotation) < 1e-9);
        assert!(back.scale.distance(local.scale) < 1e-12);
    }

    #[test]
    fn rays_meet_planes_lines_and_boxes() {
        let ray = Ray::new(Vec3d::new(0.0, 5.0, 0.0), Vec3d::new(0.0, -1.0, 0.0));
        assert_eq!(ray.plane_hit(Vec3d::ZERO, Vec3d::Y), Some(5.0));
        let t = ray
            .closest_on_line(Vec3d::new(0.0, 2.0, -3.0), Vec3d::Z)
            .unwrap();
        assert!((t - 3.0).abs() < 1e-12);
        let hit = ray.box_hit(&Xform::IDENTITY, Vec3d::new(1.0, 1.0, 1.0));
        assert_eq!(hit, Some(4.0));
        assert_eq!(snap_to(1.26, 0.25), 1.25);
        assert_eq!(snap_to(1.26, 0.0), 1.26);
    }
}
