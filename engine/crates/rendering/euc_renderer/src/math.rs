//! Renderer helpers on top of `euc_math`'s matrices.
//!
//! Conventions: right-handed, +Y up, cameras look down −Z. Clip depth is reverse-Z in 0..1:
//! the near plane is 1 and the far plane (or infinity) is 0, so `GreaterEqual` passes nearer
//! fragments and a cleared depth of 0 is "nothing drawn". Matrices are column-major, as WGSL
//! reads them.

use euc_math::{Quat, Transform, Vec3, Vec4};

/// The renderer's matrix is `euc_math`'s (REND-01). The re-export keeps `euc_renderer::Mat4`
/// and `euc_renderer::math::Mat4` paths compiling for one release.
pub use euc_math::Mat4;

/// Reverse-Z perspective. `far: None` is an infinite far plane.
pub fn perspective_reverse_z(fov_y: f32, aspect: f32, near: f32, far: Option<f32>) -> Mat4 {
    let mut m = Mat4::perspective_rh_reverse_z(fov_y, aspect, near);
    let near = near.max(1e-6);
    if let Some(far) = far.filter(|&far| far > near) {
        m.cols[2].z = near / (far - near);
        m.cols[3].z = near * far / (far - near);
    }
    m
}

/// Reverse-Z orthographic with `height` metres visible, centred on the view axis.
pub fn orthographic_reverse_z(height: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let h = height.max(1e-6) * 0.5;
    let w = h * aspect.max(1e-6);
    let far = far.max(near + 1e-6);
    Mat4::orthographic_rh(-w, w, -h, h, near, far)
}

/// The world-to-view matrix of a camera at `eye` with `rotation` (camera looks down its −Z).
pub fn view_matrix(eye: Vec3, rotation: Quat) -> Mat4 {
    Mat4::from_scale_rotation_translation(Vec3::ONE, rotation.inverse(), Vec3::ZERO)
        * Mat4::from_translation(eye * -1.0)
}

/// An instance matrix: the transform's rotation and scale, translated to `offset` (the
/// instance position relative to the render origin) plus the transform's translation.
pub fn instance_matrix(transform: &Transform, offset: Vec3) -> Mat4 {
    Mat4::from_scale_rotation_translation(
        transform.scale,
        transform.rotation,
        transform.translation + offset,
    )
}

/// What the renderer reads off a matrix beyond `euc_math`'s own methods.
pub trait Mat4Ext {
    /// `p` with w = 1 through the matrix, without the divide: clip space for a projection.
    fn clip_point(&self, p: Vec3) -> [f32; 4];
    /// The upper 3×4 rows (rotation, scale and translation) row-major, for GPU instance data.
    fn to_affine_rows(&self) -> [f32; 12];
    /// The columns as little-endian `f32`s, as a uniform buffer holds them.
    fn to_bytes(&self, out: &mut Vec<u8>);
    /// The six frustum planes `[a, b, c, d]` (inside when `a·x + b·y + c·z + d ≥ 0`),
    /// normalised: left, right, bottom, top, near, far. Assumes reverse-Z clip depth in 0..1.
    /// An infinite far plane comes out as `[0, 0, 0, 1]`, which accepts everything.
    fn frustum_planes(&self) -> [[f32; 4]; 6];
}

impl Mat4Ext for Mat4 {
    fn clip_point(&self, p: Vec3) -> [f32; 4] {
        self.mul_vec4(Vec4::from_vec3(p, 1.0)).to_array()
    }

    fn to_affine_rows(&self) -> [f32; 12] {
        let mut out = [0.0; 12];
        for r in 0..3 {
            for c in 0..4 {
                out[r * 4 + c] = self.at(r, c);
            }
        }
        out
    }

    fn to_bytes(&self, out: &mut Vec<u8>) {
        for col in self.to_cols_array() {
            for v in col {
                out.extend(v.to_le_bytes());
            }
        }
    }

    fn frustum_planes(&self) -> [[f32; 4]; 6] {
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

    /// The renderer's own matrix code before REND-01, kept to prove the switch changes no frame.
    mod before {
        use euc_math::{Quat, Vec3};

        pub type Cols = [[f32; 4]; 4];

        fn at(m: &Cols, r: usize, c: usize) -> f32 {
            m[c][r]
        }

        pub fn mul(a: &Cols, b: &Cols) -> Cols {
            let mut out = [[0.0; 4]; 4];
            for (c, col) in out.iter_mut().enumerate() {
                for (r, value) in col.iter_mut().enumerate() {
                    *value = (0..4).map(|k| at(a, r, k) * at(b, k, c)).sum();
                }
            }
            out
        }

        fn srt(scale: Vec3, rotation: Quat, translation: Vec3) -> Cols {
            let x = rotation.rotate(Vec3::X) * scale.x;
            let y = rotation.rotate(Vec3::Y) * scale.y;
            let z = rotation.rotate(Vec3::Z) * scale.z;
            [
                [x.x, x.y, x.z, 0.0],
                [y.x, y.y, y.z, 0.0],
                [z.x, z.y, z.z, 0.0],
                [translation.x, translation.y, translation.z, 1.0],
            ]
        }

        pub fn view(eye: Vec3, rotation: Quat) -> Cols {
            let mut translation = srt(Vec3::ONE, Quat::IDENTITY, Vec3::ZERO);
            translation[3] = [-eye.x, -eye.y, -eye.z, 1.0];
            mul(
                &srt(Vec3::ONE, rotation.inverse(), Vec3::ZERO),
                &translation,
            )
        }

        pub fn perspective(fov_y: f32, aspect: f32, near: f32, far: Option<f32>) -> Cols {
            let f = 1.0 / (fov_y.max(1e-4) * 0.5).tan();
            let aspect = aspect.max(1e-6);
            let near = near.max(1e-6);
            let (a, b) = match far {
                Some(far) if far > near => (near / (far - near), near * far / (far - near)),
                _ => (0.0, near),
            };
            [
                [f / aspect, 0.0, 0.0, 0.0],
                [0.0, f, 0.0, 0.0],
                [0.0, 0.0, a, -1.0],
                [0.0, 0.0, b, 0.0],
            ]
        }

        pub fn orthographic(height: f32, aspect: f32, near: f32, far: f32) -> Cols {
            let h = height.max(1e-6) * 0.5;
            let w = h * aspect.max(1e-6);
            let depth = (far - near).max(1e-6);
            [
                [1.0 / w, 0.0, 0.0, 0.0],
                [0.0, 1.0 / h, 0.0, 0.0],
                [0.0, 0.0, 1.0 / depth, 0.0],
                [0.0, 0.0, far / depth, 1.0],
            ]
        }
    }

    fn assert_same(ours: &Mat4, before: &before::Cols, tolerance: f32) {
        for (c, (ours, before)) in ours.to_cols_array().iter().zip(before).enumerate() {
            for (r, (a, b)) in ours.iter().zip(before).enumerate() {
                assert!(
                    (a - b).abs() <= tolerance * b.abs().max(1.0),
                    "({r}, {c}): {a} against {b}"
                );
            }
        }
    }

    #[test]
    fn view_projection_matches_the_old_implementation() {
        let eyes = [
            Vec3::new(1.0, 2.0, 3.0),
            Vec3::new(-40.0, 12.5, 7.0),
            Vec3::new(0.0, 0.5, -300.0),
        ];
        let targets = [
            Vec3::ZERO,
            Vec3::new(3.0, -1.0, 2.0),
            Vec3::new(0.0, 0.5, 0.0),
        ];
        for (eye, target) in eyes.into_iter().zip(targets) {
            let rotation = look_rotation(eye, target, Vec3::Y);
            let view = view_matrix(eye, rotation);
            assert_same(&view, &before::view(eye, rotation), 1e-6);
            for far in [None, Some(50.0), Some(5000.0)] {
                let proj = perspective_reverse_z(1.2, 16.0 / 9.0, 0.1, far);
                assert_same(&proj, &before::perspective(1.2, 16.0 / 9.0, 0.1, far), 1e-6);
                let old = before::mul(
                    &before::perspective(1.2, 16.0 / 9.0, 0.1, far),
                    &before::view(eye, rotation),
                );
                assert_same(&(proj * view), &old, 1e-6);
            }
            let ortho = orthographic_reverse_z(20.0, 1.5, 0.5, 300.0);
            assert_same(&ortho, &before::orthographic(20.0, 1.5, 0.5, 300.0), 1e-6);
            let old = before::mul(
                &before::orthographic(20.0, 1.5, 0.5, 300.0),
                &before::view(eye, rotation),
            );
            assert_same(&(ortho * view), &old, 1e-6);
        }
    }

    #[test]
    fn reverse_z_puts_near_at_one_and_far_at_zero() {
        let proj = perspective_reverse_z(1.0, 1.0, 0.1, Some(100.0));
        let near = proj.clip_point(Vec3::new(0.0, 0.0, -0.1));
        let far = proj.clip_point(Vec3::new(0.0, 0.0, -100.0));
        assert!(close(near[2] / near[3], 1.0));
        assert!(close(far[2] / far[3], 0.0));
        let infinite = perspective_reverse_z(1.0, 1.0, 0.1, None);
        let p = infinite.clip_point(Vec3::new(0.0, 0.0, -1.0e6));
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
        let in_view = view_matrix(eye, rotation).transform_point(target);
        assert!(close(in_view.x, 0.0) && close(in_view.y, 0.0) && in_view.z < 0.0);
    }

    #[test]
    fn instance_matrices_and_rows_follow_the_transform() {
        let transform = Transform {
            translation: Vec3::new(3.0, -1.0, 7.5),
            rotation: Quat::from_axis_angle(Vec3::new(0.3, 1.0, -0.2), 0.8),
            scale: Vec3::new(2.0, 0.5, 1.25),
        };
        let offset = Vec3::new(-2.0, 1.0, 0.5);
        let m = instance_matrix(&transform, offset);
        let p = Vec3::new(0.25, 1.5, -2.0);
        let wanted = transform.transform_point(p) + offset;
        let got = m.transform_point(p);
        assert!(close(got.x, wanted.x) && close(got.y, wanted.y) && close(got.z, wanted.z));
        let rows = m.to_affine_rows();
        assert_eq!([rows[3], rows[7], rows[11]], [1.0, 0.0, 8.0]);
        let mut bytes = Vec::new();
        m.to_bytes(&mut bytes);
        assert_eq!(bytes.len(), 64);
        assert_eq!(bytes[48..52], 1.0f32.to_le_bytes());
    }

    #[test]
    fn inverse_and_planes_agree_with_projection() {
        let eye = Vec3::new(1.0, 2.0, 3.0);
        let view = view_matrix(eye, look_rotation(eye, Vec3::ZERO, Vec3::Y));
        let vp = perspective_reverse_z(1.2, 1.5, 0.1, Some(50.0)) * view;
        let id = vp * vp.inverse().unwrap();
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
        assert!(!inside(eye + eye));
        assert!(!inside(Vec3::new(-200.0, -400.0, -600.0)));
    }
}
