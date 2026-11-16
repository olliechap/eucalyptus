//! Planes, spheres and view frustums in a local `f32` frame, and the scalar tests of an [`Aabb`]
//! against them (MATH-12).
//!
//! These are the reference implementations: the batch kernels in [`crate::query`] compute the
//! same expressions in the same order over eight boxes at a time, so both give the same bits.
//! Only IEEE add, subtract, multiply and comparisons are used after a frustum is built (which
//! also divides and takes a square root), so results are the same on every platform.

use crate::{Aabb, Mat4, Vec3};

/// A plane: the points `p` with `normal · p + d = 0`. The side the normal points to is inside.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Plane {
    pub normal: Vec3,
    pub d: f32,
}

impl Plane {
    pub const fn new(normal: Vec3, d: f32) -> Plane {
        Plane { normal, d }
    }

    /// The plane through `point` facing along `normal` (used as given, not normalised).
    pub fn from_point_normal(point: Vec3, normal: Vec3) -> Plane {
        Plane {
            normal,
            d: -normal.dot(point),
        }
    }

    /// `normal · p + d`: the distance from the plane when the normal has length 1, positive
    /// inside.
    pub fn signed_distance(&self, p: Vec3) -> f32 {
        self.normal.dot(p) + self.d
    }

    /// The same plane with a unit normal. A plane with no direction (a zero normal, as the far
    /// plane of an infinite projection has) holds everything when `d >= 0` and nothing
    /// otherwise: it becomes a zero normal with `d` of plus or minus infinity.
    pub fn normalized(&self) -> Plane {
        let len = self.normal.length();
        if len > 0.0 {
            Plane {
                normal: self.normal / len,
                d: self.d / len,
            }
        } else if len == 0.0 {
            Plane {
                normal: Vec3::ZERO,
                d: if self.d >= 0.0 {
                    f32::INFINITY
                } else {
                    f32::NEG_INFINITY
                },
            }
        } else {
            // A NaN normal stays NaN: it holds nothing.
            *self
        }
    }
}

/// A sphere in a local frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sphere {
    pub center: Vec3,
    pub radius: f32,
}

impl Sphere {
    pub const fn new(center: Vec3, radius: f32) -> Sphere {
        Sphere { center, radius }
    }

    /// True when the sphere and the box overlap or touch. A NaN anywhere gives false.
    pub fn intersects_aabb(&self, aabb: &Aabb) -> bool {
        sphere_aabb(
            [self.center.x, self.center.y, self.center.z],
            self.radius,
            [aabb.center.x, aabb.center.y, aabb.center.z],
            [
                aabb.half_extents.x,
                aabb.half_extents.y,
                aabb.half_extents.z,
            ],
        )
    }
}

/// Sphere against box: the squared distance from the sphere's centre to the box, against the
/// squared radius. Shared by the scalar test and the batch kernel so both give the same bits.
#[inline(always)]
pub(crate) fn sphere_aabb(s: [f32; 3], radius: f32, c: [f32; 3], h: [f32; 3]) -> bool {
    let gap = |i: usize| {
        let d = (c[i] - s[i]).abs() - h[i];
        // An explicit select: `f32::max` may pick either zero, and drops a NaN.
        if d > 0.0 {
            d
        } else if d <= 0.0 {
            0.0
        } else {
            f32::NAN
        }
    };
    let (x, y, z) = (gap(0), gap(1), gap(2));
    x * x + y * y + z * z <= radius * radius
}

/// Where a volume is against a frustum.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Containment {
    /// Wholly outside at least one plane.
    Outside,
    /// Not outside any plane, and not inside all of them. A box near a corner of the frustum
    /// can be reported as intersecting when it is just outside: the test is conservative.
    Intersecting,
    /// Wholly inside every plane.
    Inside,
}

/// A view volume as six planes with unit normals pointing inwards, in the order of the
/// `Frustum::LEFT` to `Frustum::FAR` indices.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Frustum {
    pub planes: [Plane; 6],
}

/// One plane's two numbers for a box: the signed distance of the centre, and the box's reach
/// along the normal. Outside when `dist < -reach`, wholly inside when `dist >= reach`. The
/// batch kernel in `query` writes the same terms in the same order over eight lanes, so both
/// give the same bits; change one and the other must change with it (a test compares them).
#[inline(always)]
pub(crate) fn plane_aabb(plane: &Plane, c: [f32; 3], h: [f32; 3]) -> (f32, f32) {
    let n = plane.normal;
    let dist = n.x * c[0] + n.y * c[1] + n.z * c[2] + plane.d;
    let reach = n.x.abs() * h[0] + n.y.abs() * h[1] + n.z.abs() * h[2];
    (dist, reach)
}

impl Frustum {
    pub const LEFT: usize = 0;
    pub const RIGHT: usize = 1;
    pub const BOTTOM: usize = 2;
    pub const TOP: usize = 3;
    pub const NEAR: usize = 4;
    pub const FAR: usize = 5;
    /// The plane mask with every plane's bit set.
    pub const ALL_PLANES: u8 = 0b11_1111;

    /// The frustum of a view-projection matrix whose clip volume is `-w <= x, y <= w` and
    /// `0 <= z <= w` with depth 1 at the near plane (reverse Z: [`Mat4::perspective_rh_reverse_z`]
    /// and [`Mat4::orthographic_rh`]). The planes are in the space the matrix maps from. The
    /// far plane of an infinite projection holds everything. A matrix with a NaN gives planes
    /// that hold nothing.
    pub fn from_view_proj(view_proj: &Mat4) -> Frustum {
        // Gribb and Hartmann: each clip inequality is a sum or difference of matrix rows.
        let row = |r: usize| {
            [
                view_proj.at(r, 0),
                view_proj.at(r, 1),
                view_proj.at(r, 2),
                view_proj.at(r, 3),
            ]
        };
        let (x, y, z, w) = (row(0), row(1), row(2), row(3));
        let plane = |a: [f32; 4], sign: f32, b: [f32; 4]| {
            Plane {
                normal: Vec3::new(a[0] + sign * b[0], a[1] + sign * b[1], a[2] + sign * b[2]),
                d: a[3] + sign * b[3],
            }
            .normalized()
        };
        const NONE: [f32; 4] = [0.0; 4];
        Frustum {
            planes: [
                plane(w, 1.0, x),
                plane(w, -1.0, x),
                plane(w, 1.0, y),
                plane(w, -1.0, y),
                // Reverse Z: the near plane is z <= w and the far plane is z >= 0.
                plane(w, -1.0, z),
                plane(z, 1.0, NONE),
            ],
        }
    }

    /// Where `aabb` is against all six planes.
    pub fn test_aabb(&self, aabb: &Aabb) -> Containment {
        let mut mask = Self::ALL_PLANES;
        self.test_aabb_masked(aabb, &mut mask)
    }

    /// Where `aabb` is against the planes whose bits are set in `mask`, for hierarchical
    /// culling: on return `mask` keeps only the planes the box straddles, so a child of this
    /// box need not test the planes its parent was wholly inside. `Inside` means inside every
    /// plane tested, and leaves `mask` at 0. On `Outside`, `mask` is left as it was.
    pub fn test_aabb_masked(&self, aabb: &Aabb, mask: &mut u8) -> Containment {
        let c = [aabb.center.x, aabb.center.y, aabb.center.z];
        let h = [
            aabb.half_extents.x,
            aabb.half_extents.y,
            aabb.half_extents.z,
        ];
        let mut straddled = 0u8;
        for (i, plane) in self.planes.iter().enumerate() {
            let bit = 1u8 << i;
            if *mask & bit == 0 {
                continue;
            }
            let (dist, reach) = plane_aabb(plane, c, h);
            // Tested as "passes", so that a NaN is outside.
            let (not_outside, inside) = (dist >= -reach, dist >= reach);
            if !not_outside {
                return Containment::Outside;
            }
            if !inside {
                straddled |= bit;
            }
        }
        *mask = straddled;
        if straddled == 0 {
            Containment::Inside
        } else {
            Containment::Intersecting
        }
    }

    /// Where `sphere` is against all six planes.
    pub fn test_sphere(&self, sphere: &Sphere) -> Containment {
        let mut inside = true;
        for plane in &self.planes {
            let dist = plane.signed_distance(sphere.center);
            let not_outside = dist >= -sphere.radius;
            if !not_outside {
                return Containment::Outside;
            }
            inside &= dist >= sphere.radius;
        }
        if inside {
            Containment::Inside
        } else {
            Containment::Intersecting
        }
    }

    /// True when `p` is inside or on every plane.
    pub fn contains_point(&self, p: Vec3) -> bool {
        self.planes.iter().all(|pl| pl.signed_distance(p) >= 0.0)
    }
}

impl Aabb {
    /// The bounds of this box after the affine transform `m` (Arvo's method): the centre is
    /// transformed and the half extents are multiplied by the absolute values of the linear
    /// part. The bottom row of `m` is not read.
    pub fn transformed(self, m: &Mat4) -> Aabb {
        let (c, h) = transform_aabb(
            &m.to_cols_array(),
            [self.center.x, self.center.y, self.center.z],
            [
                self.half_extents.x,
                self.half_extents.y,
                self.half_extents.z,
            ],
        );
        Aabb {
            center: Vec3::new(c[0], c[1], c[2]),
            half_extents: Vec3::new(h[0], h[1], h[2]),
        }
    }
}

/// Arvo's box transform on plain numbers. Shared by [`Aabb::transformed`] and the batch kernel
/// so both give the same bits.
#[inline(always)]
pub(crate) fn transform_aabb(
    cols: &[[f32; 4]; 4],
    c: [f32; 3],
    h: [f32; 3],
) -> ([f32; 3], [f32; 3]) {
    let mut center = [0.0f32; 3];
    let mut half = [0.0f32; 3];
    for r in 0..3 {
        center[r] = cols[0][r] * c[0] + cols[1][r] * c[1] + cols[2][r] * c[2] + cols[3][r];
        half[r] = cols[0][r].abs() * h[0] + cols[1][r].abs() * h[1] + cols[2][r].abs() * h[2];
    }
    (center, half)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Quat, Rng, StreamId, Transform};

    fn camera() -> Mat4 {
        // At the origin looking down -Z, 90° vertical field of view, square, near 1.
        Mat4::perspective_rh_reverse_z(std::f32::consts::FRAC_PI_2, 1.0, 1.0)
            * Mat4::look_to_rh(Vec3::ZERO, Vec3::FORWARD, Vec3::UP)
    }

    fn cube(center: Vec3, half: f32) -> Aabb {
        Aabb {
            center,
            half_extents: Vec3::new(half, half, half),
        }
    }

    #[test]
    fn plane_distance_and_normalisation() {
        let p = Plane::from_point_normal(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 4.0, 0.0));
        assert_eq!(p.signed_distance(Vec3::new(5.0, 2.0, -3.0)), 0.0);
        let n = p.normalized();
        assert_eq!(n.normal, Vec3::Y);
        assert_eq!(n.signed_distance(Vec3::new(0.0, 5.0, 0.0)), 3.0);
        assert_eq!(n.signed_distance(Vec3::new(0.0, -1.0, 0.0)), -3.0);
        // No direction: everything or nothing.
        let all = Plane::new(Vec3::ZERO, 0.5).normalized();
        assert_eq!((all.normal, all.d), (Vec3::ZERO, f32::INFINITY));
        let none = Plane::new(Vec3::ZERO, -0.5).normalized();
        assert_eq!(none.d, f32::NEG_INFINITY);
        assert!(Plane::new(Vec3::new(f32::NAN, 0.0, 0.0), 1.0)
            .normalized()
            .normal
            .x
            .is_nan());
    }

    #[test]
    fn frustum_planes_of_a_perspective_camera_face_inwards() {
        let f = Frustum::from_view_proj(&camera());
        for plane in &f.planes[..5] {
            assert!((plane.normal.length() - 1.0).abs() < 1e-6, "{plane:?}");
        }
        // The near plane is 1 m ahead, facing forward; the far plane is at infinity.
        assert!((f.planes[Frustum::NEAR].normal - Vec3::FORWARD).length() < 1e-6);
        assert!((f.planes[Frustum::NEAR].d + 1.0).abs() < 1e-6);
        assert_eq!(f.planes[Frustum::FAR].d, f32::INFINITY);
        // 90° field of view: the side planes are at 45°.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        assert!((f.planes[Frustum::LEFT].normal - Vec3::new(s, 0.0, -s)).length() < 1e-6);
        assert!((f.planes[Frustum::RIGHT].normal - Vec3::new(-s, 0.0, -s)).length() < 1e-6);
        assert!((f.planes[Frustum::BOTTOM].normal - Vec3::new(0.0, s, -s)).length() < 1e-6);
        assert!((f.planes[Frustum::TOP].normal - Vec3::new(0.0, -s, -s)).length() < 1e-6);
        assert!(f.contains_point(Vec3::new(0.0, 0.0, -10.0)));
        assert!(f.contains_point(Vec3::new(9.0, -9.0, -10.0)));
        assert!(!f.contains_point(Vec3::new(11.0, 0.0, -10.0)));
        assert!(!f.contains_point(Vec3::new(0.0, 0.0, -0.5)));
        assert!(!f.contains_point(Vec3::new(0.0, 0.0, 10.0)));
        assert!(f.contains_point(Vec3::new(0.0, 0.0, -1.0e9)));
    }

    #[test]
    fn frustum_of_an_orthographic_box_is_that_box() {
        let m = Mat4::orthographic_rh(-4.0, 6.0, -1.0, 3.0, 2.0, 50.0);
        let f = Frustum::from_view_proj(&m);
        for (p, inside) in [
            (Vec3::new(0.0, 0.0, -10.0), true),
            (Vec3::new(-3.99, -0.99, -2.01), true),
            (Vec3::new(5.99, 2.99, -49.9), true),
            (Vec3::new(-4.1, 0.0, -10.0), false),
            (Vec3::new(6.1, 0.0, -10.0), false),
            (Vec3::new(0.0, -1.1, -10.0), false),
            (Vec3::new(0.0, 3.1, -10.0), false),
            (Vec3::new(0.0, 0.0, -1.9), false),
            (Vec3::new(0.0, 0.0, -50.1), false),
        ] {
            assert_eq!(f.contains_point(p), inside, "{p:?}");
        }
        assert!((f.planes[Frustum::FAR].normal - Vec3::Z).length() < 1e-6);
    }

    #[test]
    fn boxes_classify_as_outside_intersecting_or_inside() {
        let f = Frustum::from_view_proj(&camera());
        assert_eq!(
            f.test_aabb(&cube(Vec3::new(0.0, 0.0, -10.0), 1.0)),
            Containment::Inside
        );
        assert_eq!(
            f.test_aabb(&cube(Vec3::new(10.0, 0.0, -10.0), 1.0)),
            Containment::Intersecting
        );
        assert_eq!(
            f.test_aabb(&cube(Vec3::new(13.0, 0.0, -10.0), 1.0)),
            Containment::Outside
        );
        assert_eq!(
            f.test_aabb(&cube(Vec3::new(0.0, 0.0, 5.0), 1.0)),
            Containment::Outside
        );
        // Around the camera: straddles every plane but the far one.
        assert_eq!(
            f.test_aabb(&cube(Vec3::ZERO, 2.0)),
            Containment::Intersecting
        );
        // A NaN box is outside, and so is any box against a NaN frustum.
        let nan = cube(Vec3::new(f32::NAN, 0.0, -10.0), 1.0);
        assert_eq!(f.test_aabb(&nan), Containment::Outside);
        let mut broken = camera();
        broken.cols[0].x = f32::NAN;
        let broken = Frustum::from_view_proj(&broken);
        assert_eq!(
            broken.test_aabb(&cube(Vec3::new(0.0, 0.0, -10.0), 1.0)),
            Containment::Outside
        );
    }

    #[test]
    fn the_plane_mask_keeps_only_straddled_planes() {
        let f = Frustum::from_view_proj(&camera());
        // A parent box across the right plane only.
        let parent = cube(Vec3::new(10.0, 0.0, -10.0), 2.0);
        let mut mask = Frustum::ALL_PLANES;
        assert_eq!(
            f.test_aabb_masked(&parent, &mut mask),
            Containment::Intersecting
        );
        assert_eq!(mask, 1 << Frustum::RIGHT);
        // A child inside the frustum is inside with only that plane tested.
        let mut child_mask = mask;
        let child = cube(Vec3::new(8.5, 0.0, -10.0), 0.4);
        assert_eq!(
            f.test_aabb_masked(&child, &mut child_mask),
            Containment::Inside
        );
        assert_eq!(child_mask, 0);
        // A child past the right plane is outside, and the mask is left alone.
        let mut child_mask = mask;
        let child = cube(Vec3::new(11.7, 0.0, -10.0), 0.2);
        assert_eq!(
            f.test_aabb_masked(&child, &mut child_mask),
            Containment::Outside
        );
        assert_eq!(child_mask, mask);
        // No planes to test: inside.
        let mut none = 0;
        assert_eq!(
            f.test_aabb_masked(&cube(Vec3::new(500.0, 0.0, 500.0), 1.0), &mut none),
            Containment::Inside
        );
    }

    #[test]
    fn masked_and_unmasked_tests_agree_down_a_hierarchy() {
        // For a child inside its parent, testing only the planes the parent straddled gives
        // the same answer as testing all six.
        let f = Frustum::from_view_proj(&camera());
        let mut rng = Rng::stream(12, StreamId::from_name("volumes.masked"));
        let mut span = |r: f32| (rng.f32() * 2.0 - 1.0) * r;
        let mut seen = [0u32; 3];
        for _ in 0..20_000 {
            let parent = Aabb {
                center: Vec3::new(span(40.0), span(40.0), span(40.0) - 20.0),
                half_extents: Vec3::new(
                    span(8.0).abs() + 1.0,
                    span(8.0).abs() + 1.0,
                    span(8.0).abs() + 1.0,
                ),
            };
            let mut mask = Frustum::ALL_PLANES;
            let verdict = f.test_aabb_masked(&parent, &mut mask);
            seen[verdict as usize] += 1;
            if verdict == Containment::Outside {
                continue;
            }
            let half = parent.half_extents * 0.4;
            let child = Aabb {
                center: parent.center
                    + Vec3::new(
                        span(parent.half_extents.x - half.x),
                        span(parent.half_extents.y - half.y),
                        span(parent.half_extents.z - half.z),
                    ),
                half_extents: half,
            };
            let mut child_mask = mask;
            assert_eq!(
                f.test_aabb_masked(&child, &mut child_mask),
                f.test_aabb(&child),
                "{parent:?} {child:?}"
            );
        }
        assert!(seen.iter().all(|n| *n > 500), "{seen:?}");
    }

    #[test]
    fn a_box_test_is_never_wrong_about_a_point_it_holds() {
        // Conservative, never the other way: a box that holds a point inside the frustum is
        // not Outside, and a box reported Inside has all eight corners inside.
        let f = Frustum::from_view_proj(&camera());
        let mut rng = Rng::stream(13, StreamId::from_name("volumes.points"));
        let mut span = |r: f32| (rng.f32() * 2.0 - 1.0) * r;
        for _ in 0..20_000 {
            let aabb = Aabb {
                center: Vec3::new(span(30.0), span(30.0), span(30.0) - 15.0),
                half_extents: Vec3::new(span(5.0).abs(), span(5.0).abs(), span(5.0).abs()),
            };
            let verdict = f.test_aabb(&aabb);
            let corners = (0..8).map(|i| {
                let s = |bit: u32| if i >> bit & 1 == 0 { -1.0 } else { 1.0 };
                aabb.center
                    + Vec3::new(
                        aabb.half_extents.x * s(0),
                        aabb.half_extents.y * s(1),
                        aabb.half_extents.z * s(2),
                    )
            });
            let inside = corners.filter(|c| f.contains_point(*c)).count();
            match verdict {
                Containment::Outside => assert_eq!(inside, 0, "{aabb:?}"),
                // A corner on a plane can round either way.
                Containment::Inside => assert!(inside >= 7, "{aabb:?}"),
                Containment::Intersecting => {}
            }
        }
    }

    #[test]
    fn spheres_classify_against_the_frustum_and_overlap_boxes() {
        let f = Frustum::from_view_proj(&camera());
        let at = |x: f32, r: f32| Sphere::new(Vec3::new(x, 0.0, -10.0), r);
        assert_eq!(f.test_sphere(&at(0.0, 1.0)), Containment::Inside);
        assert_eq!(f.test_sphere(&at(10.0, 1.0)), Containment::Intersecting);
        assert_eq!(f.test_sphere(&at(12.0, 1.0)), Containment::Outside);
        assert_eq!(f.test_sphere(&at(f32::NAN, 1.0)), Containment::Outside);

        let unit = cube(Vec3::ZERO, 1.0);
        assert!(Sphere::new(Vec3::ZERO, 0.1).intersects_aabb(&unit));
        assert!(Sphere::new(Vec3::new(2.0, 0.0, 0.0), 1.0).intersects_aabb(&unit));
        assert!(!Sphere::new(Vec3::new(2.01, 0.0, 0.0), 1.0).intersects_aabb(&unit));
        // Off a corner the distance is diagonal: (1, 1, 1) to (2, 2, 2) is √3.
        assert!(Sphere::new(Vec3::new(2.0, 2.0, 2.0), 1.74).intersects_aabb(&unit));
        assert!(!Sphere::new(Vec3::new(2.0, 2.0, 2.0), 1.72).intersects_aabb(&unit));
        assert!(!Sphere::new(Vec3::new(f32::NAN, 0.0, 0.0), 9.0).intersects_aabb(&unit));
        assert!(!Sphere::new(Vec3::ZERO, f32::NAN).intersects_aabb(&unit));
    }

    #[test]
    fn a_transformed_box_holds_every_transformed_corner() {
        let mut rng = Rng::stream(14, StreamId::from_name("volumes.transform"));
        let mut span = |r: f32| (rng.f32() * 2.0 - 1.0) * r;
        for _ in 0..2_000 {
            let aabb = Aabb {
                center: Vec3::new(span(20.0), span(20.0), span(20.0)),
                half_extents: Vec3::new(span(4.0).abs(), span(4.0).abs(), span(4.0).abs()),
            };
            let t = Transform {
                translation: Vec3::new(span(100.0), span(100.0), span(100.0)),
                rotation: Quat::from_axis_angle(
                    Vec3::new(span(1.0), span(1.0), span(1.0) + 1.5),
                    span(3.0),
                ),
                scale: Vec3::new(span(2.0) + 2.5, span(2.0) + 2.5, span(2.0) + 2.5),
            };
            let m = Mat4::from_transform(&t);
            let out = aabb.transformed(&m);
            let slack = 1e-3;
            for i in 0..8 {
                let s = |bit: u32| if i >> bit & 1 == 0 { -1.0 } else { 1.0 };
                let corner = aabb.center
                    + Vec3::new(
                        aabb.half_extents.x * s(0),
                        aabb.half_extents.y * s(1),
                        aabb.half_extents.z * s(2),
                    );
                let d = m.transform_point(corner) - out.center;
                assert!(
                    d.x.abs() <= out.half_extents.x + slack
                        && d.y.abs() <= out.half_extents.y + slack
                        && d.z.abs() <= out.half_extents.z + slack,
                    "{aabb:?} {t:?}"
                );
            }
        }
        // The identity leaves a box alone, and a translation moves only its centre.
        let aabb = cube(Vec3::new(1.0, 2.0, 3.0), 0.5);
        assert_eq!(aabb.transformed(&Mat4::IDENTITY), aabb);
        let moved = aabb.transformed(&Mat4::from_translation(Vec3::new(10.0, 0.0, -1.0)));
        assert_eq!(moved, cube(Vec3::new(11.0, 2.0, 2.0), 0.5));
    }
}
