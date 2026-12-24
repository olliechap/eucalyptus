//! Quaternion and affine helpers the runtime needs that `euc_math` does not have yet.

use euc_math::{det, Quat, Transform, Vec3};

pub(crate) fn qdot(a: Quat, b: Quat) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w
}

pub(crate) fn qneg(q: Quat) -> Quat {
    Quat {
        x: -q.x,
        y: -q.y,
        z: -q.z,
        w: -q.w,
    }
}

/// Unit length, or identity when `q` is zero or not finite.
pub(crate) fn qnorm(q: Quat) -> Quat {
    let n = qdot(q, q);
    if !(n.is_finite() && n > 1e-20) {
        return Quat::IDENTITY;
    }
    let inv = 1.0 / n.sqrt();
    Quat {
        x: q.x * inv,
        y: q.y * inv,
        z: q.z * inv,
        w: q.w * inv,
    }
}

pub(crate) fn qfrom(v: [f32; 4]) -> Quat {
    Quat {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

/// `b` moved into the hemisphere of `a`.
pub(crate) fn qalign(a: Quat, b: Quat) -> Quat {
    if qdot(a, b) < 0.0 {
        qneg(b)
    } else {
        b
    }
}

/// Normalised lerp along the shorter arc.
pub(crate) fn nlerp(a: Quat, b: Quat, t: f32) -> Quat {
    let b = qalign(a, b);
    qnorm(Quat {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
        z: a.z + (b.z - a.z) * t,
        w: a.w + (b.w - a.w) * t,
    })
}

/// Spherical lerp along the shorter arc; nlerp when the two are nearly equal.
///
/// Not `euc_math`'s `Quat::slerp` (MATH-11), on purpose: this runs on the fixed tick (clip
/// sampling, aim and foot IK on servers and in prediction), and `Quat::slerp` takes the angle
/// with `det::atan2` where this takes `acos`, and normalises differently, so moving to it changes
/// every pose's bits. Its `acos` and `sin` are `det`'s (VER-41): the platform's bits with strict
/// mode off, the same bits on every platform with it on.
pub(crate) fn slerp(a: Quat, b: Quat, t: f32) -> Quat {
    let b = qalign(a, b);
    let dot = qdot(a, b).min(1.0);
    if dot > 0.9995 {
        return nlerp(a, b, t);
    }
    let theta = det::acos(dot);
    let sin = det::sin(theta);
    let wa = det::sin((1.0 - t) * theta) / sin;
    let wb = det::sin(t * theta) / sin;
    qnorm(Quat {
        x: a.x * wa + b.x * wb,
        y: a.y * wa + b.y * wb,
        z: a.z * wa + b.z * wb,
        w: a.w * wa + b.w * wb,
    })
}

/// The shortest rotation that turns unit vector `from` onto unit vector `to`.
pub(crate) fn qfrom_to(from: Vec3, to: Vec3) -> Quat {
    let d = from.dot(to);
    if d < -0.999_999 {
        // Opposite: turn half way round any perpendicular axis.
        let axis = if from.x.abs() < 0.9 {
            from.cross(Vec3::X)
        } else {
            from.cross(Vec3::Y)
        };
        return Quat::from_axis_angle(axis, std::f32::consts::PI);
    }
    let c = from.cross(to);
    qnorm(Quat {
        x: c.x,
        y: c.y,
        z: c.z,
        w: 1.0 + d,
    })
}

/// The twist of `q` about +Y, in radians.
pub(crate) fn yaw_of(q: Quat) -> f32 {
    if q.y.abs() < 1e-12 && q.w.abs() < 1e-12 {
        return 0.0;
    }
    2.0 * det::atan2(q.y, q.w)
}

/// `a` wrapped into `-PI..=PI`.
pub(crate) fn wrap_angle(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let mut a = a % tau;
    if a > std::f32::consts::PI {
        a -= tau;
    } else if a < -std::f32::consts::PI {
        a += tau;
    }
    a
}

pub(crate) fn vmul(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

pub(crate) fn vfinite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

pub(crate) fn vfrom(v: [f32; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

/// `parent * child` for TRS transforms, with the rotation renormalised. Exact for uniform
/// scale, which skeletons use. `Transform::mul_transform` with animation's own `qnorm` on the
/// rotation: the same bits as before MATH-15 (IEEE `+` and `*` commute exactly), and the
/// renormalisation stays animation's, since pose hashes depend on it.
pub(crate) fn compose(parent: &Transform, child: &Transform) -> Transform {
    let t = parent.mul_transform(child);
    Transform {
        rotation: qnorm(t.rotation),
        ..t
    }
}

/// A 3x4 affine matrix kept as three rows, each `[x, y, z, translation]`. A point `p` maps to
/// `(row0 . (p, 1), row1 . (p, 1), row2 . (p, 1))`. This is the `SkinningPalette` element: 48
/// bytes, the layout a GPU storage buffer of `mat3x4<f32>` rows reads.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Mat3x4 {
    pub rows: [[f32; 4]; 3],
}

impl Default for Mat3x4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat3x4 {
    pub const IDENTITY: Self = Self {
        rows: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    };

    /// The matrix `T * R * S` of a transform.
    pub fn from_transform(t: &Transform) -> Self {
        let Quat { x, y, z, w } = t.rotation;
        let s = t.scale;
        let (x2, y2, z2) = (x + x, y + y, z + z);
        let (xx, xy, xz) = (x * x2, x * y2, x * z2);
        let (yy, yz, zz) = (y * y2, y * z2, z * z2);
        let (wx, wy, wz) = (w * x2, w * y2, w * z2);
        Self {
            rows: [
                [
                    (1.0 - (yy + zz)) * s.x,
                    (xy - wz) * s.y,
                    (xz + wy) * s.z,
                    t.translation.x,
                ],
                [
                    (xy + wz) * s.x,
                    (1.0 - (xx + zz)) * s.y,
                    (yz - wx) * s.z,
                    t.translation.y,
                ],
                [
                    (xz - wy) * s.x,
                    (yz + wx) * s.y,
                    (1.0 - (xx + yy)) * s.z,
                    t.translation.z,
                ],
            ],
        }
    }

    /// From a column-major 4x4 matrix (`m[column][row]`, the asset pipeline's layout). The
    /// bottom row is dropped.
    pub fn from_cols(m: [[f32; 4]; 4]) -> Self {
        Self {
            rows: std::array::from_fn(|r| [m[0][r], m[1][r], m[2][r], m[3][r]]),
        }
    }

    /// The column-major 4x4 form, with `[0, 0, 0, 1]` as the bottom row.
    pub fn to_cols(&self) -> [[f32; 4]; 4] {
        let r = &self.rows;
        [
            [r[0][0], r[1][0], r[2][0], 0.0],
            [r[0][1], r[1][1], r[2][1], 0.0],
            [r[0][2], r[1][2], r[2][2], 0.0],
            [r[0][3], r[1][3], r[2][3], 1.0],
        ]
    }

    /// `self * rhs`: `rhs` applies first.
    pub fn mul(&self, rhs: &Mat3x4) -> Mat3x4 {
        let a = &self.rows;
        let b = &rhs.rows;
        let mut out = [[0.0f32; 4]; 3];
        for (r, row) in out.iter_mut().enumerate() {
            for (c, value) in row.iter_mut().enumerate() {
                let mut v = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
                if c == 3 {
                    v += a[r][3];
                }
                *value = v;
            }
        }
        Mat3x4 { rows: out }
    }

    /// The matrix that undoes this one, or `None` when it flattens space or is not finite.
    pub fn inverse(&self) -> Option<Mat3x4> {
        let col = |c: usize| Vec3::new(self.rows[0][c], self.rows[1][c], self.rows[2][c]);
        let (a, b, c, t) = (col(0), col(1), col(2), col(3));
        let det = a.dot(b.cross(c));
        let rows = [b.cross(c), c.cross(a), a.cross(b)].map(|r| {
            let r = r * (1.0 / det);
            [r.x, r.y, r.z, -r.dot(t)]
        });
        let out = Mat3x4 { rows };
        (det != 0.0 && out.is_finite()).then_some(out)
    }

    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        let r = &self.rows;
        Vec3::new(
            r[0][0] * p.x + r[0][1] * p.y + r[0][2] * p.z + r[0][3],
            r[1][0] * p.x + r[1][1] * p.y + r[1][2] * p.z + r[1][3],
            r[2][0] * p.x + r[2][1] * p.y + r[2][2] * p.z + r[2][3],
        )
    }

    pub fn translation(&self) -> Vec3 {
        Vec3::new(self.rows[0][3], self.rows[1][3], self.rows[2][3])
    }

    pub fn is_finite(&self) -> bool {
        self.rows.iter().flatten().all(|v| v.is_finite())
    }
}

/// FNV-1a, 64 bits. Stable across platforms; used for skeleton, graph and pose hashes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fnv(pub u64);

impl Fnv {
    pub fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= *b as u64;
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    pub fn f32(&mut self, v: f32) {
        self.bytes(&v.to_bits().to_le_bytes());
    }
}

/// A stable 32-bit id for a name, for notify cues and tags.
pub(crate) fn name_id(name: &str) -> u32 {
    let mut h = Fnv::new();
    h.bytes(name.as_bytes());
    (h.0 ^ (h.0 >> 32)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_matches_the_pipeline_reference() {
        let t = Transform {
            translation: Vec3::new(1.0, -2.0, 0.5),
            rotation: qnorm(Quat {
                x: 0.3,
                y: -0.2,
                z: 0.1,
                w: 0.9,
            }),
            scale: Vec3::new(1.5, 1.5, 1.5),
        };
        let ir = euc_asset_pipeline::ir::Transform {
            translation: [1.0, -2.0, 0.5],
            rotation: [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
            scale: [1.5; 3],
        };
        let a = Mat3x4::from_transform(&t);
        let b = Mat3x4::from_cols(ir.to_matrix());
        for (x, y) in a.rows.iter().flatten().zip(b.rows.iter().flatten()) {
            assert!((x - y).abs() < 1e-6);
        }
        let p = Vec3::new(0.2, 0.4, -1.0);
        let via_t = t.transform_point(p);
        let via_m = a.transform_point(p);
        assert!((via_t - via_m).length() < 1e-5);
        let composed = a.mul(&a);
        let twice = a.transform_point(a.transform_point(p));
        assert!((composed.transform_point(p) - twice).length() < 1e-4);
        assert_eq!(Mat3x4::from_cols(a.to_cols()), a);
    }

    #[test]
    fn quaternion_helpers() {
        let a = Quat::from_axis_angle(Vec3::Y, 0.5);
        let b = Quat::from_axis_angle(Vec3::Y, 1.5);
        assert!((yaw_of(slerp(a, b, 0.5)) - 1.0).abs() < 1e-5);
        assert!((yaw_of(nlerp(a, qneg(b), 0.0)) - 0.5).abs() < 1e-5);
        let r = qfrom_to(Vec3::Y, Vec3::X);
        assert!((r.rotate(Vec3::Y) - Vec3::X).length() < 1e-5);
        let flip = qfrom_to(Vec3::Y, Vec3::new(0.0, -1.0, 0.0));
        assert!((flip.rotate(Vec3::Y) - Vec3::new(0.0, -1.0, 0.0)).length() < 1e-5);
        assert!((wrap_angle(3.0 * std::f32::consts::PI) - std::f32::consts::PI).abs() < 1e-5);
    }
}
