//! Matrices for views and instances.
//!
//! Conventions: right-handed, +Y up, cameras look down −Z. Clip depth is reverse-Z in 0..1:
//! the near plane is 1 and the far plane (or infinity) is 0, so `GreaterEqual` passes nearer
//! fragments and a cleared depth of 0 is "nothing drawn". Matrices are column-major, as WGSL
//! reads them.

use euc_math::{Quat, Transform, Vec3};

/// A column-major 4×4 matrix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4 {
    pub cols: [[f32; 4]; 4],
}

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat4 {
    pub const IDENTITY: Self = Self {
        cols: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    /// Element at `row`, `col`.
    pub fn at(&self, row: usize, col: usize) -> f32 {
        self.cols[col][row]
    }

    pub fn mul(&self, rhs: &Mat4) -> Mat4 {
        let mut out = [[0.0; 4]; 4];
        for (c, col) in out.iter_mut().enumerate() {
            for (r, value) in col.iter_mut().enumerate() {
                *value = (0..4).map(|k| self.at(r, k) * rhs.at(k, c)).sum();
            }
        }
        Mat4 { cols: out }
    }

    pub fn mul_vec4(&self, v: [f32; 4]) -> [f32; 4] {
        let mut out = [0.0; 4];
        for (r, value) in out.iter_mut().enumerate() {
            *value = (0..4).map(|k| self.at(r, k) * v[k]).sum();
        }
        out
    }

    /// `p` with w = 1, without the divide.
    pub fn project_point(&self, p: Vec3) -> [f32; 4] {
        self.mul_vec4([p.x, p.y, p.z, 1.0])
    }

    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        let v = self.project_point(p);
        Vec3::new(v[0], v[1], v[2])
    }

    pub fn translation(t: Vec3) -> Mat4 {
        let mut m = Self::IDENTITY;
        m.cols[3] = [t.x, t.y, t.z, 1.0];
        m
    }

    /// Rotation, then scale first: `T * R * S`.
    pub fn from_scale_rotation_translation(scale: Vec3, rotation: Quat, translation: Vec3) -> Mat4 {
        let x = rotation.rotate(Vec3::X) * scale.x;
        let y = rotation.rotate(Vec3::Y) * scale.y;
        let z = rotation.rotate(Vec3::Z) * scale.z;
        Mat4 {
            cols: [
                [x.x, x.y, x.z, 0.0],
                [y.x, y.y, y.z, 0.0],
                [z.x, z.y, z.z, 0.0],
                [translation.x, translation.y, translation.z, 1.0],
            ],
        }
    }

    /// An instance matrix: the transform's rotation and scale, translated to `offset` (the
    /// instance position relative to the render origin) plus the transform's translation.
    pub fn from_transform(transform: &Transform, offset: Vec3) -> Mat4 {
        Self::from_scale_rotation_translation(
            transform.scale,
            transform.rotation,
            transform.translation + offset,
        )
    }

    /// The world-to-view matrix of a camera at `eye` with `rotation` (camera looks down its −Z).
    pub fn view(eye: Vec3, rotation: Quat) -> Mat4 {
        let inverse = rotation.inverse();
        let rot = Self::from_scale_rotation_translation(Vec3::ONE, inverse, Vec3::ZERO);
        rot.mul(&Self::translation(eye * -1.0))
    }

    /// Reverse-Z perspective. `far: None` is an infinite far plane.
    pub fn perspective_reverse_z(fov_y: f32, aspect: f32, near: f32, far: Option<f32>) -> Mat4 {
        let f = 1.0 / (fov_y.max(1e-4) * 0.5).tan();
        let aspect = aspect.max(1e-6);
        let near = near.max(1e-6);
        let (a, b) = match far {
            Some(far) if far > near => (near / (far - near), near * far / (far - near)),
            _ => (0.0, near),
        };
        Mat4 {
            cols: [
                [f / aspect, 0.0, 0.0, 0.0],
                [0.0, f, 0.0, 0.0],
                [0.0, 0.0, a, -1.0],
                [0.0, 0.0, b, 0.0],
            ],
        }
    }

    /// Reverse-Z orthographic with `height` metres visible.
    pub fn orthographic_reverse_z(height: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
        let h = height.max(1e-6) * 0.5;
        let w = h * aspect.max(1e-6);
        let depth = (far - near).max(1e-6);
        Mat4 {
            cols: [
                [1.0 / w, 0.0, 0.0, 0.0],
                [0.0, 1.0 / h, 0.0, 0.0],
                [0.0, 0.0, 1.0 / depth, 0.0],
                [0.0, 0.0, far / depth, 1.0],
            ],
        }
    }

    pub fn transpose(&self) -> Mat4 {
        let mut out = [[0.0; 4]; 4];
        for (c, col) in out.iter_mut().enumerate() {
            for (r, value) in col.iter_mut().enumerate() {
                *value = self.cols[r][c];
            }
        }
        Mat4 { cols: out }
    }

    /// The inverse, or `None` for a singular matrix.
    pub fn inverse(&self) -> Option<Mat4> {
        let m: Vec<f64> = (0..16)
            .map(|i| f64::from(self.cols[i / 4][i % 4]))
            .collect();
        let mut inv = [0.0f64; 16];
        inv[0] = m[5] * m[10] * m[15] - m[5] * m[11] * m[14] - m[9] * m[6] * m[15]
            + m[9] * m[7] * m[14]
            + m[13] * m[6] * m[11]
            - m[13] * m[7] * m[10];
        inv[4] = -m[4] * m[10] * m[15] + m[4] * m[11] * m[14] + m[8] * m[6] * m[15]
            - m[8] * m[7] * m[14]
            - m[12] * m[6] * m[11]
            + m[12] * m[7] * m[10];
        inv[8] = m[4] * m[9] * m[15] - m[4] * m[11] * m[13] - m[8] * m[5] * m[15]
            + m[8] * m[7] * m[13]
            + m[12] * m[5] * m[11]
            - m[12] * m[7] * m[9];
        inv[12] = -m[4] * m[9] * m[14] + m[4] * m[10] * m[13] + m[8] * m[5] * m[14]
            - m[8] * m[6] * m[13]
            - m[12] * m[5] * m[10]
            + m[12] * m[6] * m[9];
        inv[1] = -m[1] * m[10] * m[15] + m[1] * m[11] * m[14] + m[9] * m[2] * m[15]
            - m[9] * m[3] * m[14]
            - m[13] * m[2] * m[11]
            + m[13] * m[3] * m[10];
        inv[5] = m[0] * m[10] * m[15] - m[0] * m[11] * m[14] - m[8] * m[2] * m[15]
            + m[8] * m[3] * m[14]
            + m[12] * m[2] * m[11]
            - m[12] * m[3] * m[10];
        inv[9] = -m[0] * m[9] * m[15] + m[0] * m[11] * m[13] + m[8] * m[1] * m[15]
            - m[8] * m[3] * m[13]
            - m[12] * m[1] * m[11]
            + m[12] * m[3] * m[9];
        inv[13] = m[0] * m[9] * m[14] - m[0] * m[10] * m[13] - m[8] * m[1] * m[14]
            + m[8] * m[2] * m[13]
            + m[12] * m[1] * m[10]
            - m[12] * m[2] * m[9];
        inv[2] = m[1] * m[6] * m[15] - m[1] * m[7] * m[14] - m[5] * m[2] * m[15]
            + m[5] * m[3] * m[14]
            + m[13] * m[2] * m[7]
            - m[13] * m[3] * m[6];
        inv[6] = -m[0] * m[6] * m[15] + m[0] * m[7] * m[14] + m[4] * m[2] * m[15]
            - m[4] * m[3] * m[14]
            - m[12] * m[2] * m[7]
            + m[12] * m[3] * m[6];
        inv[10] = m[0] * m[5] * m[15] - m[0] * m[7] * m[13] - m[4] * m[1] * m[15]
            + m[4] * m[3] * m[13]
            + m[12] * m[1] * m[7]
            - m[12] * m[3] * m[5];
        inv[14] = -m[0] * m[5] * m[14] + m[0] * m[6] * m[13] + m[4] * m[1] * m[14]
            - m[4] * m[2] * m[13]
            - m[12] * m[1] * m[6]
            + m[12] * m[2] * m[5];
        inv[3] = -m[1] * m[6] * m[11] + m[1] * m[7] * m[10] + m[5] * m[2] * m[11]
            - m[5] * m[3] * m[10]
            - m[9] * m[2] * m[7]
            + m[9] * m[3] * m[6];
        inv[7] = m[0] * m[6] * m[11] - m[0] * m[7] * m[10] - m[4] * m[2] * m[11]
            + m[4] * m[3] * m[10]
            + m[8] * m[2] * m[7]
            - m[8] * m[3] * m[6];
        inv[11] = -m[0] * m[5] * m[11] + m[0] * m[7] * m[9] + m[4] * m[1] * m[11]
            - m[4] * m[3] * m[9]
            - m[8] * m[1] * m[7]
            + m[8] * m[3] * m[5];
        inv[15] = m[0] * m[5] * m[10] - m[0] * m[6] * m[9] - m[4] * m[1] * m[10]
            + m[4] * m[2] * m[9]
            + m[8] * m[1] * m[6]
            - m[8] * m[2] * m[5];
        let det = m[0] * inv[0] + m[1] * inv[4] + m[2] * inv[8] + m[3] * inv[12];
        if det.abs() < 1e-30 {
            return None;
        }
        let mut cols = [[0.0f32; 4]; 4];
        for i in 0..16 {
            cols[i / 4][i % 4] = (inv[i] / det) as f32;
        }
        Some(Mat4 { cols })
    }

    /// The upper 3×4 rows (rotation, scale and translation) row-major, for GPU instance data.
    pub fn to_affine_rows(&self) -> [f32; 12] {
        let mut out = [0.0; 12];
        for r in 0..3 {
            for c in 0..4 {
                out[r * 4 + c] = self.at(r, c);
            }
        }
        out
    }

    pub fn to_bytes(&self, out: &mut Vec<u8>) {
        for col in &self.cols {
            for v in col {
                out.extend(v.to_le_bytes());
            }
        }
    }

    /// The six frustum planes `[a, b, c, d]` (inside when `a·x + b·y + c·z + d ≥ 0`), normalised:
    /// left, right, bottom, top, near, far. Assumes reverse-Z clip depth in 0..1. An infinite far
    /// plane comes out as `[0, 0, 0, 1]`, which accepts everything.
    pub fn frustum_planes(&self) -> [[f32; 4]; 6] {
        let row = |r: usize| [self.at(r, 0), self.at(r, 1), self.at(r, 2), self.at(r, 3)];
        let (x, y, z, w) = (row(0), row(1), row(2), row(3));
        let add = |a: [f32; 4], b: [f32; 4]| [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]];
        let sub = |a: [f32; 4], b: [f32; 4]| [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]];
        let planes = [
            add(w, x),
            sub(w, x),
            add(w, y),
            sub(w, y),
            sub(w, z), // reverse-Z near: z_clip <= w
            z,         // reverse-Z far: z_clip >= 0
        ];
        planes.map(|p| {
            let len = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            if len < 1e-12 {
                [0.0, 0.0, 0.0, 1.0]
            } else {
                [p[0] / len, p[1] / len, p[2] / len, p[3] / len]
            }
        })
    }
}

/// `a * b`: rotate by `b`, then by `a`.
pub fn quat_mul(a: Quat, b: Quat) -> Quat {
    Quat {
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
    }
}

/// The rotation that makes a camera at `eye` look at `target` with `up` roughly up.
pub fn look_rotation(eye: Vec3, target: Vec3, up: Vec3) -> Quat {
    let back = (eye - target).normalize_or_zero();
    if back.length() < 0.5 {
        return Quat::IDENTITY;
    }
    let mut right = up.cross(back).normalize_or_zero();
    if right.length() < 0.5 {
        right = Vec3::X.cross(back).normalize_or_zero();
    }
    let true_up = back.cross(right);
    quat_from_basis(right, true_up, back)
}

/// The rotation whose local X, Y and Z axes are the given orthonormal vectors.
pub fn quat_from_basis(x: Vec3, y: Vec3, z: Vec3) -> Quat {
    let trace = x.x + y.y + z.z;
    let (qx, qy, qz, qw);
    if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        qw = 0.25 * s;
        qx = (y.z - z.y) / s;
        qy = (z.x - x.z) / s;
        qz = (x.y - y.x) / s;
    } else if x.x > y.y && x.x > z.z {
        let s = (1.0 + x.x - y.y - z.z).sqrt() * 2.0;
        qw = (y.z - z.y) / s;
        qx = 0.25 * s;
        qy = (y.x + x.y) / s;
        qz = (z.x + x.z) / s;
    } else if y.y > z.z {
        let s = (1.0 + y.y - x.x - z.z).sqrt() * 2.0;
        qw = (z.x - x.z) / s;
        qx = (y.x + x.y) / s;
        qy = 0.25 * s;
        qz = (z.y + y.z) / s;
    } else {
        let s = (1.0 + z.z - x.x - y.y).sqrt() * 2.0;
        qw = (x.y - y.x) / s;
        qx = (z.x + x.z) / s;
        qy = (z.y + y.z) / s;
        qz = 0.25 * s;
    }
    let n = (qx * qx + qy * qy + qz * qz + qw * qw).sqrt().max(1e-12);
    Quat {
        x: qx / n,
        y: qy / n,
        z: qz / n,
        w: qw / n,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn reverse_z_puts_near_at_one_and_far_at_zero() {
        let proj = Mat4::perspective_reverse_z(1.0, 1.0, 0.1, Some(100.0));
        let near = proj.project_point(Vec3::new(0.0, 0.0, -0.1));
        let far = proj.project_point(Vec3::new(0.0, 0.0, -100.0));
        assert!(close(near[2] / near[3], 1.0));
        assert!(close(far[2] / far[3], 0.0));
        let infinite = Mat4::perspective_reverse_z(1.0, 1.0, 0.1, None);
        let p = infinite.project_point(Vec3::new(0.0, 0.0, -1.0e6));
        assert!(p[2] / p[3] > 0.0 && p[2] / p[3] < 1e-5);
    }

    #[test]
    fn look_rotation_points_the_camera_at_the_target() {
        let eye = Vec3::new(3.0, 2.0, 5.0);
        let target = Vec3::new(0.0, 0.5, 0.0);
        let rotation = look_rotation(eye, target, Vec3::Y);
        let forward = rotation.rotate(Vec3::FORWARD);
        let wanted = (target - eye).normalize_or_zero();
        assert!(forward.dot(wanted) > 0.9999, "{forward:?}");
        let view = Mat4::view(eye, rotation);
        let in_view = view.transform_point(target);
        assert!(close(in_view.x, 0.0) && close(in_view.y, 0.0) && in_view.z < 0.0);
    }

    /// `euc_math`'s matrices (MATH-01) give the same numbers as this module's, so REND-01 can
    /// switch to them without changing a frame.
    #[test]
    fn euc_math_matrices_match_the_renderer_conventions() {
        fn same(ours: &Mat4, theirs: &euc_math::Mat4) {
            for (c, (ours, theirs)) in ours.cols.iter().zip(theirs.to_cols_array()).enumerate() {
                for (r, (a, b)) in ours.iter().zip(theirs).enumerate() {
                    assert!(
                        (a - b).abs() <= 1e-5 * a.abs().max(1.0),
                        "({r}, {c}): {a} {b}"
                    );
                }
            }
        }
        same(
            &Mat4::perspective_reverse_z(1.2, 16.0 / 9.0, 0.1, None),
            &euc_math::Mat4::perspective_rh_reverse_z(1.2, 16.0 / 9.0, 0.1),
        );
        let (height, aspect) = (20.0, 1.5);
        let (h, w) = (height * 0.5, height * 0.5 * aspect);
        same(
            &Mat4::orthographic_reverse_z(height, aspect, 0.5, 300.0),
            &euc_math::Mat4::orthographic_rh(-w, w, -h, h, 0.5, 300.0),
        );
        let transform = Transform {
            translation: Vec3::new(3.0, -1.0, 7.5),
            rotation: Quat::from_axis_angle(Vec3::new(0.3, 1.0, -0.2), 0.8),
            scale: Vec3::new(2.0, 0.5, 1.25),
        };
        same(
            &Mat4::from_transform(&transform, Vec3::ZERO),
            &euc_math::Mat4::from_transform(&transform),
        );
        let eye = Vec3::new(1.0, 2.0, 3.0);
        let rotation = look_rotation(eye, Vec3::ZERO, Vec3::Y);
        let view = Mat4::view(eye, rotation);
        let look = euc_math::Mat4::look_to_rh(
            eye,
            rotation.rotate(Vec3::FORWARD),
            rotation.rotate(Vec3::UP),
        );
        same(&view, &look);
        let vp = Mat4::perspective_reverse_z(1.2, 1.5, 0.1, Some(50.0)).mul(&view);
        let theirs = euc_math::Mat4::from_cols_array(vp.cols);
        same(&vp.inverse().unwrap(), &theirs.inverse().unwrap());
        same(&vp.transpose(), &theirs.transpose());
    }

    #[test]
    fn inverse_and_planes_agree_with_projection() {
        let view = Mat4::view(
            Vec3::new(1.0, 2.0, 3.0),
            look_rotation(Vec3::new(1.0, 2.0, 3.0), Vec3::ZERO, Vec3::Y),
        );
        let proj = Mat4::perspective_reverse_z(1.2, 1.5, 0.1, Some(50.0));
        let vp = proj.mul(&view);
        let inv = vp.inverse().unwrap();
        let id = vp.mul(&inv);
        for r in 0..4 {
            for c in 0..4 {
                assert!(close(id.at(r, c), if r == c { 1.0 } else { 0.0 }));
            }
        }
        let planes = vp.frustum_planes();
        let inside = |p: Vec3| {
            planes
                .iter()
                .all(|pl| pl[0] * p.x + pl[1] * p.y + pl[2] * p.z + pl[3] >= 0.0)
        };
        assert!(inside(Vec3::ZERO));
        assert!(!inside(Vec3::new(1.0, 2.0, 3.0) + Vec3::new(1.0, 2.0, 3.0)));
        assert!(!inside(Vec3::new(-200.0, -400.0, -600.0)));
    }
}
