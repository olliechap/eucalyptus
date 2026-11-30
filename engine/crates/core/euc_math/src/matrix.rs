//! 4-vectors and matrices: [`Vec4`], [`Vec3A`], [`Mat3`] and [`Mat4`].
//!
//! Conventions, as everywhere in the engine: right-handed, +Y up, −Z forward. Matrices are
//! column-major (`cols[c]` is column `c`), as WGSL reads them, and multiply column vectors
//! (`m * v`). Clip depth is reverse-Z in 0..1: the near plane maps to 1 and the far plane, or
//! infinity, to 0.

use std::ops::{Add, Mul, Sub};

use crate::{Quat, Transform, Vec3};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[repr(C)]
pub struct Vec4 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Vec4 {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0, 0.0);
    pub const ONE: Self = Self::new(1.0, 1.0, 1.0, 1.0);
    pub const X: Self = Self::new(1.0, 0.0, 0.0, 0.0);
    pub const Y: Self = Self::new(0.0, 1.0, 0.0, 0.0);
    pub const Z: Self = Self::new(0.0, 0.0, 1.0, 0.0);
    pub const W: Self = Self::new(0.0, 0.0, 0.0, 1.0);

    pub const fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { x, y, z, w }
    }

    /// `v` with `w` as its fourth component.
    pub const fn from_vec3(v: Vec3, w: f32) -> Self {
        Self::new(v.x, v.y, v.z, w)
    }

    /// The first three components.
    pub const fn truncate(self) -> Vec3 {
        Vec3::new(self.x, self.y, self.z)
    }

    pub const fn to_array(self) -> [f32; 4] {
        [self.x, self.y, self.z, self.w]
    }

    pub fn dot(self, rhs: Self) -> f32 {
        self.x * rhs.x + self.y * rhs.y + self.z * rhs.z + self.w * rhs.w
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn lerp(self, rhs: Self, t: f32) -> Self {
        self + (rhs - self) * t
    }
}

impl Add for Vec4 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(
            self.x + rhs.x,
            self.y + rhs.y,
            self.z + rhs.z,
            self.w + rhs.w,
        )
    }
}

impl Sub for Vec4 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::new(
            self.x - rhs.x,
            self.y - rhs.y,
            self.z - rhs.z,
            self.w - rhs.w,
        )
    }
}

impl Mul<f32> for Vec4 {
    type Output = Self;
    fn mul(self, rhs: f32) -> Self {
        Self::new(self.x * rhs, self.y * rhs, self.z * rhs, self.w * rhs)
    }
}

/// A [`Vec3`] padded to 16 bytes and 16-byte aligned, for computation; the fourth lane is
/// always zero. Store [`Vec3`] (12 bytes) where memory matters and convert in registers.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[repr(C, align(16))]
pub struct Vec3A {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    _pad: f32,
}

impl Vec3A {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);
    pub const ONE: Self = Self::new(1.0, 1.0, 1.0);

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z, _pad: 0.0 }
    }

    pub const fn from_vec3(v: Vec3) -> Self {
        Self::new(v.x, v.y, v.z)
    }

    pub const fn to_vec3(self) -> Vec3 {
        Vec3::new(self.x, self.y, self.z)
    }

    pub fn dot(self, rhs: Self) -> f32 {
        self.x * rhs.x + self.y * rhs.y + self.z * rhs.z
    }

    pub fn cross(self, rhs: Self) -> Self {
        Self::from_vec3(self.to_vec3().cross(rhs.to_vec3()))
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn normalize_or_zero(self) -> Self {
        Self::from_vec3(self.to_vec3().normalize_or_zero())
    }
}

impl From<Vec3> for Vec3A {
    fn from(v: Vec3) -> Self {
        Self::from_vec3(v)
    }
}

impl From<Vec3A> for Vec3 {
    fn from(v: Vec3A) -> Self {
        v.to_vec3()
    }
}

impl Add for Vec3A {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }
}

impl Sub for Vec3A {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

impl Mul<f32> for Vec3A {
    type Output = Self;
    fn mul(self, rhs: f32) -> Self {
        Self::new(self.x * rhs, self.y * rhs, self.z * rhs)
    }
}

/// A column-major 3×3 matrix: rotation and scale.
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(C)]
pub struct Mat3 {
    pub cols: [Vec3; 3],
}

impl Default for Mat3 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat3 {
    pub const IDENTITY: Self = Self {
        cols: [Vec3::X, Vec3::Y, Vec3::Z],
    };

    pub const fn from_cols(x: Vec3, y: Vec3, z: Vec3) -> Self {
        Self { cols: [x, y, z] }
    }

    /// The rotation `q` as a matrix: its columns are the rotated axes.
    pub fn from_quat(q: Quat) -> Self {
        Self::from_cols(q.rotate(Vec3::X), q.rotate(Vec3::Y), q.rotate(Vec3::Z))
    }

    /// Rotation after scale: `R * S`.
    pub fn from_scale_rotation(scale: Vec3, rotation: Quat) -> Self {
        let r = Self::from_quat(rotation);
        Self::from_cols(
            r.cols[0] * scale.x,
            r.cols[1] * scale.y,
            r.cols[2] * scale.z,
        )
    }

    /// The element in `row` of column `col`.
    pub fn at(&self, row: usize, col: usize) -> f32 {
        let c = self.cols[col];
        [c.x, c.y, c.z][row]
    }

    pub fn mul_vec3(&self, v: Vec3) -> Vec3 {
        self.cols[0] * v.x + self.cols[1] * v.y + self.cols[2] * v.z
    }

    pub fn transpose(&self) -> Self {
        let row = |r: usize| Vec3::new(self.at(r, 0), self.at(r, 1), self.at(r, 2));
        Self::from_cols(row(0), row(1), row(2))
    }

    pub fn determinant(&self) -> f32 {
        self.cols[0].dot(self.cols[1].cross(self.cols[2]))
    }

    /// The inverse, or `None` for a singular matrix.
    pub fn inverse(&self) -> Option<Self> {
        let det = self.determinant();
        if det.abs() < 1e-20 || !det.is_finite() {
            return None;
        }
        let [a, b, c] = self.cols;
        // Rows of the inverse are the cross products of column pairs over the determinant.
        let rows = [b.cross(c), c.cross(a), a.cross(b)].map(|r| r * (1.0 / det));
        Some(Self::from_cols(rows[0], rows[1], rows[2]).transpose())
    }
}

impl Mul for Mat3 {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self::from_cols(
            self.mul_vec3(rhs.cols[0]),
            self.mul_vec3(rhs.cols[1]),
            self.mul_vec3(rhs.cols[2]),
        )
    }
}

impl Mul<Vec3> for Mat3 {
    type Output = Vec3;
    fn mul(self, v: Vec3) -> Vec3 {
        self.mul_vec3(v)
    }
}

/// A column-major 4×4 matrix: transforms, views and projections.
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(C)]
pub struct Mat4 {
    pub cols: [Vec4; 4],
}

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat4 {
    pub const IDENTITY: Self = Self {
        cols: [Vec4::X, Vec4::Y, Vec4::Z, Vec4::W],
    };

    pub const fn from_cols(x: Vec4, y: Vec4, z: Vec4, w: Vec4) -> Self {
        Self { cols: [x, y, z, w] }
    }

    /// The element in `row` of column `col`.
    pub fn at(&self, row: usize, col: usize) -> f32 {
        self.cols[col].to_array()[row]
    }

    /// The columns as arrays, as a GPU buffer holds them.
    pub fn to_cols_array(&self) -> [[f32; 4]; 4] {
        self.cols.map(Vec4::to_array)
    }

    pub fn from_cols_array(cols: [[f32; 4]; 4]) -> Self {
        Self {
            cols: cols.map(|[x, y, z, w]| Vec4::new(x, y, z, w)),
        }
    }

    pub fn from_translation(t: Vec3) -> Self {
        let mut m = Self::IDENTITY;
        m.cols[3] = Vec4::from_vec3(t, 1.0);
        m
    }

    /// Translation after rotation after scale: `T * R * S`.
    pub fn from_scale_rotation_translation(scale: Vec3, rotation: Quat, translation: Vec3) -> Self {
        let m = Mat3::from_scale_rotation(scale, rotation);
        Self::from_cols(
            Vec4::from_vec3(m.cols[0], 0.0),
            Vec4::from_vec3(m.cols[1], 0.0),
            Vec4::from_vec3(m.cols[2], 0.0),
            Vec4::from_vec3(translation, 1.0),
        )
    }

    /// The matrix of `t`: it maps a point as [`Transform::transform_point`] does.
    pub fn from_transform(t: &Transform) -> Self {
        Self::from_scale_rotation_translation(t.scale, t.rotation, t.translation)
    }

    /// Reverse-Z perspective with an infinite far plane: view-space `z = -near` maps to depth 1
    /// and depth falls towards 0 with distance. `fov_y` is the vertical field of view in radians.
    pub fn perspective_rh_reverse_z(fov_y: f32, aspect: f32, near: f32) -> Self {
        let f = 1.0 / crate::det::tan(fov_y.max(1e-4) * 0.5);
        let aspect = aspect.max(1e-6);
        let near = near.max(1e-6);
        Self::from_cols(
            Vec4::new(f / aspect, 0.0, 0.0, 0.0),
            Vec4::new(0.0, f, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 0.0, -1.0),
            Vec4::new(0.0, 0.0, near, 0.0),
        )
    }

    /// Reverse-Z orthographic: the box `left..right`, `bottom..top` and view-space depth
    /// `-near..-far` maps to clip x and y in −1..1 and depth 1 (near) to 0 (far).
    pub fn orthographic_rh(
        left: f32,
        right: f32,
        bottom: f32,
        top: f32,
        near: f32,
        far: f32,
    ) -> Self {
        let width = right - left;
        let height = top - bottom;
        let depth = far - near;
        Self::from_cols(
            Vec4::new(2.0 / width, 0.0, 0.0, 0.0),
            Vec4::new(0.0, 2.0 / height, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0 / depth, 0.0),
            Vec4::new(
                -(right + left) / width,
                -(top + bottom) / height,
                far / depth,
                1.0,
            ),
        )
    }

    /// The world-to-view matrix of a camera at `eye` looking along `dir` with `up` roughly up:
    /// the camera looks down its −Z with +Y up.
    pub fn look_to_rh(eye: Vec3, dir: Vec3, up: Vec3) -> Self {
        let f = dir.normalize_or_zero();
        let s = f.cross(up).normalize_or_zero();
        let u = s.cross(f);
        Self::from_cols(
            Vec4::new(s.x, u.x, -f.x, 0.0),
            Vec4::new(s.y, u.y, -f.y, 0.0),
            Vec4::new(s.z, u.z, -f.z, 0.0),
            Vec4::new(-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0),
        )
    }

    pub fn mul_vec4(&self, v: Vec4) -> Vec4 {
        self.cols[0] * v.x + self.cols[1] * v.y + self.cols[2] * v.z + self.cols[3] * v.w
    }

    /// `p` as a point (w = 1) through an affine matrix, without a divide.
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        self.mul_vec4(Vec4::from_vec3(p, 1.0)).truncate()
    }

    /// `v` as a direction (w = 0): rotated and scaled, not translated.
    pub fn transform_vector(&self, v: Vec3) -> Vec3 {
        self.mul_vec4(Vec4::from_vec3(v, 0.0)).truncate()
    }

    /// `p` through a projection, divided by w.
    pub fn project_point(&self, p: Vec3) -> Vec3 {
        let v = self.mul_vec4(Vec4::from_vec3(p, 1.0));
        v.truncate() * (1.0 / v.w)
    }

    pub fn transpose(&self) -> Self {
        let row = |r: usize| Vec4::new(self.at(r, 0), self.at(r, 1), self.at(r, 2), self.at(r, 3));
        Self::from_cols(row(0), row(1), row(2), row(3))
    }

    /// The inverse, or `None` for a singular matrix. Computed in `f64` by cofactors.
    pub fn inverse(&self) -> Option<Self> {
        let m: [[f64; 4]; 4] = self.to_cols_array().map(|c| c.map(f64::from));
        // m[c][r]: the 2×2 minors of the bottom two rows and of the top two rows.
        let a = |r: usize, c: usize| m[c][r];
        let s0 = a(0, 0) * a(1, 1) - a(1, 0) * a(0, 1);
        let s1 = a(0, 0) * a(1, 2) - a(1, 0) * a(0, 2);
        let s2 = a(0, 0) * a(1, 3) - a(1, 0) * a(0, 3);
        let s3 = a(0, 1) * a(1, 2) - a(1, 1) * a(0, 2);
        let s4 = a(0, 1) * a(1, 3) - a(1, 1) * a(0, 3);
        let s5 = a(0, 2) * a(1, 3) - a(1, 2) * a(0, 3);
        let c5 = a(2, 2) * a(3, 3) - a(3, 2) * a(2, 3);
        let c4 = a(2, 1) * a(3, 3) - a(3, 1) * a(2, 3);
        let c3 = a(2, 1) * a(3, 2) - a(3, 1) * a(2, 2);
        let c2 = a(2, 0) * a(3, 3) - a(3, 0) * a(2, 3);
        let c1 = a(2, 0) * a(3, 2) - a(3, 0) * a(2, 2);
        let c0 = a(2, 0) * a(3, 1) - a(3, 0) * a(2, 1);
        let det = s0 * c5 - s1 * c4 + s2 * c3 + s3 * c2 - s4 * c1 + s5 * c0;
        if det.abs() < 1e-30 || !det.is_finite() {
            return None;
        }
        let inv = 1.0 / det;
        // b[r][c] is the inverse's element in row r, column c.
        let b = [
            [
                a(1, 1) * c5 - a(1, 2) * c4 + a(1, 3) * c3,
                -a(0, 1) * c5 + a(0, 2) * c4 - a(0, 3) * c3,
                a(3, 1) * s5 - a(3, 2) * s4 + a(3, 3) * s3,
                -a(2, 1) * s5 + a(2, 2) * s4 - a(2, 3) * s3,
            ],
            [
                -a(1, 0) * c5 + a(1, 2) * c2 - a(1, 3) * c1,
                a(0, 0) * c5 - a(0, 2) * c2 + a(0, 3) * c1,
                -a(3, 0) * s5 + a(3, 2) * s2 - a(3, 3) * s1,
                a(2, 0) * s5 - a(2, 2) * s2 + a(2, 3) * s1,
            ],
            [
                a(1, 0) * c4 - a(1, 1) * c2 + a(1, 3) * c0,
                -a(0, 0) * c4 + a(0, 1) * c2 - a(0, 3) * c0,
                a(3, 0) * s4 - a(3, 1) * s2 + a(3, 3) * s0,
                -a(2, 0) * s4 + a(2, 1) * s2 - a(2, 3) * s0,
            ],
            [
                -a(1, 0) * c3 + a(1, 1) * c1 - a(1, 2) * c0,
                a(0, 0) * c3 - a(0, 1) * c1 + a(0, 2) * c0,
                -a(3, 0) * s3 + a(3, 1) * s1 - a(3, 2) * s0,
                a(2, 0) * s3 - a(2, 1) * s1 + a(2, 2) * s0,
            ],
        ];
        let mut cols = [[0.0f32; 4]; 4];
        for (r, row) in b.iter().enumerate() {
            for (c, value) in row.iter().enumerate() {
                cols[c][r] = (value * inv) as f32;
            }
        }
        Some(Self::from_cols_array(cols))
    }
}

impl Mul for Mat4 {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self {
            cols: rhs.cols.map(|c| self.mul_vec4(c)),
        }
    }
}

impl Mul<Vec4> for Mat4 {
    type Output = Vec4;
    fn mul(self, v: Vec4) -> Vec4 {
        self.mul_vec4(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rng, StreamId};

    fn close(a: f32, b: f32, tolerance: f32) -> bool {
        (a - b).abs() <= tolerance
    }

    fn assert_identity(m: &Mat4, tolerance: f32) {
        for r in 0..4 {
            for c in 0..4 {
                let want = if r == c { 1.0 } else { 0.0 };
                assert!(close(m.at(r, c), want, tolerance), "({r}, {c}) of {m:?}");
            }
        }
    }

    fn random_transform(rng: &mut Rng) -> Transform {
        let mut signed = |scale: f32| (rng.f32() * 2.0 - 1.0) * scale;
        let axis = Vec3::new(signed(1.0), signed(1.0), signed(1.0));
        let angle = signed(std::f32::consts::PI);
        let translation = Vec3::new(signed(10.0), signed(10.0), signed(10.0));
        let scale = Vec3::new(
            1.25 + signed(0.75),
            1.25 + signed(0.75),
            1.25 + signed(0.75),
        );
        Transform {
            translation,
            rotation: Quat::from_axis_angle(
                if axis.length() > 1e-3 { axis } else { Vec3::Y },
                angle,
            ),
            scale,
        }
    }

    #[test]
    fn sizes_and_alignments() {
        use std::mem::{align_of, size_of};
        assert_eq!((size_of::<Vec4>(), align_of::<Vec4>()), (16, 4));
        assert_eq!((size_of::<Vec3A>(), align_of::<Vec3A>()), (16, 16));
        assert_eq!((size_of::<Mat3>(), align_of::<Mat3>()), (36, 4));
        assert_eq!((size_of::<Mat4>(), align_of::<Mat4>()), (64, 4));
    }

    #[test]
    fn inverse_times_self_is_identity() {
        let mut rng = Rng::stream(11, StreamId(1));
        for _ in 0..1_000 {
            // Products of two random transforms with a shear-free scale: invertible and well
            // conditioned, so f32 round-off stays inside the tolerance.
            let a = Mat4::from_transform(&random_transform(&mut rng));
            let b = Mat4::from_transform(&random_transform(&mut rng));
            let m = a * b;
            let inverse = m.inverse().expect("invertible");
            assert_identity(&(m * inverse), 1e-4);
            assert_identity(&(inverse * m), 1e-4);
            let m3 = Mat3::from_scale_rotation(Vec3::new(2.0, 0.5, 1.5), Quat::IDENTITY);
            let i3 = m3.inverse().unwrap() * m3;
            assert!(close(i3.at(0, 0), 1.0, 1e-5) && close(i3.at(1, 0), 0.0, 1e-5));
        }
        assert!(Mat4::from_cols_array([[0.0; 4]; 4]).inverse().is_none());
        assert!(Mat3::from_cols(Vec3::X, Vec3::X, Vec3::Z)
            .inverse()
            .is_none());
    }

    #[test]
    fn perspective_maps_near_to_one_far_to_zero() {
        let proj = Mat4::perspective_rh_reverse_z(1.0, 16.0 / 9.0, 0.1);
        let near = proj.project_point(Vec3::new(0.0, 0.0, -0.1));
        assert!(close(near.z, 1.0, 1e-6), "{near:?}");
        let mid = proj.project_point(Vec3::new(0.0, 0.0, -10.0));
        assert!(close(mid.z, 0.01, 1e-6), "{mid:?}");
        let far = proj.project_point(Vec3::new(0.0, 0.0, -1.0e7));
        assert!(far.z > 0.0 && far.z < 1e-7, "{far:?}");
        // The top of the view at the near plane maps to y = 1.
        let top = (0.5f32).tan() * 0.1;
        assert!(close(
            proj.project_point(Vec3::new(0.0, top, -0.1)).y,
            1.0,
            1e-5
        ));

        let ortho = Mat4::orthographic_rh(-2.0, 4.0, -1.0, 3.0, 0.5, 50.0);
        let near = ortho.project_point(Vec3::new(-2.0, -1.0, -0.5));
        let far = ortho.project_point(Vec3::new(4.0, 3.0, -50.0));
        assert!(close(near.x, -1.0, 1e-6) && close(near.y, -1.0, 1e-6) && close(near.z, 1.0, 1e-6));
        assert!(close(far.x, 1.0, 1e-6) && close(far.y, 1.0, 1e-6) && close(far.z, 0.0, 1e-6));
    }

    #[test]
    fn transform_round_trip_through_mat4() {
        let mut rng = Rng::stream(12, StreamId(1));
        for _ in 0..100 {
            let t = random_transform(&mut rng);
            let m = Mat4::from_transform(&t);
            let p = Vec3::new(rng.f32() * 4.0, rng.f32() - 2.0, rng.f32() * 3.0);
            let want = t.transform_point(p);
            let got = m.transform_point(p);
            assert!((want - got).length() < 1e-4, "{want:?} {got:?}");
            let back = m.inverse().unwrap().transform_point(got);
            assert!((back - p).length() < 1e-4, "{back:?} {p:?}");
            let direction = m.transform_vector(Vec3::X);
            let want = t.rotation.rotate(Vec3::X * t.scale.x);
            assert!((direction - want).length() < 1e-4);
        }
    }

    #[test]
    fn look_to_matches_quat_basis() {
        let mut rng = Rng::stream(13, StreamId(1));
        for _ in 0..100 {
            let camera = Transform {
                scale: Vec3::ONE,
                ..random_transform(&mut rng)
            };
            let q = camera.rotation;
            let view = Mat4::look_to_rh(
                camera.translation,
                q.rotate(Vec3::FORWARD),
                q.rotate(Vec3::UP),
            );
            // The view matrix is the inverse of the camera's world matrix.
            let world = Mat4::from_transform(&camera);
            assert_identity(&(view * world), 1e-4);
            // A point straight ahead of the camera is on its −Z axis.
            let ahead = camera.translation + q.rotate(Vec3::FORWARD) * 5.0;
            let in_view = view.transform_point(ahead);
            assert!(
                (in_view - Vec3::new(0.0, 0.0, -5.0)).length() < 1e-4,
                "{in_view:?}"
            );
        }
    }

    #[test]
    fn vec4_and_vec3a_arithmetic() {
        let v = Vec4::new(1.0, 2.0, 3.0, 4.0);
        assert_eq!(v.dot(Vec4::ONE), 10.0);
        assert_eq!((v - v) * 2.0 + Vec4::W, Vec4::W);
        assert_eq!(Vec4::from_vec3(Vec3::Y, 1.0).truncate(), Vec3::Y);
        let a = Vec3A::from(Vec3::X);
        assert_eq!(
            a.cross(Vec3A::new(0.0, 1.0, 0.0)),
            Vec3A::new(0.0, 0.0, 1.0)
        );
        assert_eq!(Vec3::from(a * 3.0), Vec3::new(3.0, 0.0, 0.0));
        let m3 = Mat3::from_quat(Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_2));
        assert!((m3 * Vec3::X - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-6);
        assert!(close(m3.determinant(), 1.0, 1e-6));
        assert_eq!(Mat4::IDENTITY * v, v);
        assert_eq!(Mat4::IDENTITY.transpose(), Mat4::IDENTITY);
    }
}
