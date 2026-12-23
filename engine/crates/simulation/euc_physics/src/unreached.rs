//! Which speculative contacts a fast body's motion does not reach within the tick (PHYS-57).
//!
//! A fast body's contacts look ahead by as far as it moves in a tick, up to 0.5 m
//! (`physics.ccd_swept_speed_mps` times a tick), and the solver treats each one as an endless plane
//! at its distance along its normal. Past the end of a shape the plane is still there: a car 0.28 m
//! above a road meets the end face of the next slab, though it passes over it, and stops. Such a
//! contact is dropped here, and only when it is proven that the two shapes stay apart for the whole
//! tick: one direction along which every point of one stays short of every point of the other, at
//! the start, at the end and so in between, by more than the distance at which any contact is made.
//! What cannot be proven is kept as it was.
//!
//! parry's GJK between one shape swept along the motion and the other proposes the direction, and so
//! do the faces nearest to it, since the least error in it is centimetres at the far end of a long
//! slab. The proof is this file's own arithmetic on the shapes' support points, so a poor direction
//! can only keep a contact. Only `+ - * /`, comparisons and `sqrt`. No allocation.

use rapier3d::math::{Pose, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::query::gjk::{closest_points, CsoPoint, GJKResult, VoronoiSimplex};
use rapier3d::parry::shape::{ConvexPolyhedron, Shape, SupportMap, TypedShape};

/// How far a contact's point may be outside the box of the part it lies on.
const ON_PART: f32 = 0.01;

/// A body that turns further than this in a tick (radians) keeps all its contacts: the bound on
/// what a straight line misses of the turn is then of the size of the shape.
const MAX_TURN: f32 = 0.5;

/// The cosine under which two directions are one. A contact whose own normal is what keeps the
/// shapes apart is a true plane between them: it holds nothing back that does not reach it, so it
/// stays as it was. Over a tick of 1.3 m (80 m/s) the angle is worth 2 cm.
const SAME: f32 = 0.9999;

/// One collider of a contact pair and its body's motion over the tick.
pub(crate) struct Moving<'a> {
    pub shape: &'a dyn Shape,
    /// The collider's pose at the start of the tick.
    pub pose: Pose,
    /// What the body turns about.
    pub center: Vector,
    /// The body's path over the tick.
    pub path: Vector,
    /// The body's turn over the tick: its axis times the angle.
    pub turn: Vector,
    /// The contact's point on this collider, in the world.
    pub point: Vector,
}

/// Whether the shapes stay more than `margin` apart for the whole tick, wherever the contact may
/// come from: every part of either shape that its point lies on. Not if `normal`, the contact's
/// from the first to the second, is itself what keeps them apart.
pub(crate) fn stays_apart(a: &Moving, b: &Moving, normal: Vector, margin: f32) -> bool {
    let turns = a.turn.length_squared().max(b.turn.length_squared());
    let sized = (a.path - b.path).length_squared() + turns;
    // The negation also catches what is not a number, which parry's GJK panics on.
    if !sized.is_finite() || turns > MAX_TURN * MAX_TURN {
        return false;
    }
    every_part(a, &mut |part_a, pose_a| {
        every_part(
            b,
            &mut |part_b, pose_b| match (part_a.as_support_map(), part_b.as_support_map()) {
                (Some(sa), Some(sb)) => {
                    let (a, b) = (
                        Part::new(a, part_a, sa, pose_a),
                        Part::new(b, part_b, sb, pose_b),
                    );
                    a.stays_apart(&b, normal, margin)
                }
                _ => false,
            },
        )
    })
}

/// Whether `f` holds for every part of the shape whose box has the contact's point, and there is
/// one. A contact of a mesh names one triangle only until the backend merges it with its
/// neighbours' (`contact_clustering`), so the parts are found by the point.
fn every_part(m: &Moving, f: &mut dyn FnMut(&dyn Shape, &Pose) -> bool) -> bool {
    let (mut found, mut all) = (false, true);
    let around = || {
        let at = m.pose.inverse_transform_point(m.point);
        Aabb::new(at, at).loosened(ON_PART)
    };
    if let Some(composite) = m.shape.as_composite_shape() {
        for part in composite.bvh().intersect_aabb(&around()) {
            composite.map_part_at(part, &mut |local, shape, _| {
                let pose = local.map_or(m.pose, |local| m.pose * *local);
                found = true;
                all = all && f(shape, &pose);
            });
            if !all {
                return false;
            }
        }
    } else if let Some(field) = m.shape.as_heightfield() {
        field.map_elements_in_local_aabb(&around(), &mut |_, triangle| {
            found = true;
            all = all && f(triangle, &m.pose);
        });
    } else {
        return f(m.shape, &m.pose);
    }
    found && all
}

/// One convex shape and its motion.
struct Part<'a> {
    shape: &'a dyn Shape,
    support: &'a dyn SupportMap,
    pose: &'a Pose,
    /// From the pose's origin to what the body turns about.
    center: Vector,
    path: Vector,
    turn: Vector,
    /// How far a point of it can be from the straight path it is given, for the turn.
    bend: f32,
}

impl<'a> Part<'a> {
    fn new(m: &Moving, shape: &'a dyn Shape, support: &'a dyn SupportMap, pose: &'a Pose) -> Self {
        let center = m.center - pose.translation;
        let bend = if m.turn == Vector::ZERO {
            0.0
        } else {
            let ball = shape.compute_local_bounding_sphere();
            let far = center.length() + ball.center.length() + ball.radius;
            0.5 * m.turn.length_squared() * far
        };
        Self {
            shape,
            support,
            pose,
            center,
            path: m.path,
            turn: m.turn,
            bend,
        }
    }

    /// How far the shape reaches along `u` from its pose's origin, at the start of the tick and
    /// after the turn: a point `r` from the centre moves by `turn × r`, whose part along `u` is
    /// `(u × turn) · r`. The third is the size of the numbers, for their rounding.
    fn reach(&self, u: Vector) -> (f32, f32, f32) {
        let at = |dir: Vector| {
            let local = self.pose.rotation.inverse() * dir;
            self.pose.rotation * self.support.local_support_point(local)
        };
        let first = at(u);
        let start = u.dot(first);
        if self.turn == Vector::ZERO {
            return (start, start, first.length());
        }
        let turned = u + u.cross(self.turn);
        let last = at(turned);
        let end = u.dot(self.center) + turned.dot(last - self.center);
        let size = first.length().max(last.length()) + self.center.length();
        (start, end, size)
    }

    fn stays_apart(&self, other: &Part, normal: Vector, margin: f32) -> bool {
        let path = self.path - other.path;
        let to = self.pose.inv_mul(other.pose);
        let swept = Swept {
            shape: self.support,
            path: self.pose.rotation.inverse() * path,
        };
        let mut simplex = VoronoiSimplex::new();
        let from = to.translation.try_normalize().unwrap_or(Vector::X);
        simplex.reset(CsoPoint::from_shapes(&to, &swept, other.support, from));
        let GJKResult::ClosestPoints(_, _, dir) =
            closest_points(&to, &swept, other.support, f32::MAX, true, &mut simplex)
        else {
            return false;
        };
        let Some(u) = (self.pose.rotation * dir).try_normalize() else {
            return false;
        };
        let own = face(self.shape, dir).map(|n| self.pose.rotation * n);
        let theirs = face(other.shape, other.pose.rotation.inverse() * -u);
        let theirs = theirs.map(|n| -(other.pose.rotation * n));
        [Some(u), theirs, own]
            .into_iter()
            .flatten()
            .any(|u| u.dot(normal) < SAME && self.gap(other, u, path) > margin)
    }

    /// The least distance along the unit `u` between the two over the tick, or less.
    fn gap(&self, other: &Part, u: Vector, path: Vector) -> f32 {
        let between = other.pose.translation - self.pose.translation;
        let (start_a, end_a, size_a) = self.reach(u);
        let (start_b, end_b, size_b) = other.reach(-u);
        let start = u.dot(between) - start_a - start_b;
        let end = u.dot(between) - end_a - end_b - u.dot(path);
        let rounding = 8.0 * f32::EPSILON * (between.length() + size_a + size_b);
        // Every point moves in a straight line but for `bend`, so the least of the two ends holds
        // for all of the tick.
        start.min(end) - self.bend - other.bend - rounding
    }
}

/// The unit normal of the shape's flat face that looks nearest to `dir`, all in the shape's frame.
fn face(shape: &dyn Shape, dir: Vector) -> Option<Vector> {
    let toward = |axis: Vector| if axis.dot(dir) < 0.0 { -axis } else { axis };
    let cuboid = || {
        let size = dir.abs();
        toward(if size.x >= size.y && size.x >= size.z {
            Vector::X
        } else if size.y >= size.z {
            Vector::Y
        } else {
            Vector::Z
        })
    };
    let hull = |p: &ConvexPolyhedron| {
        let mut best = (f32::MIN, None);
        for f in p.faces() {
            let along = f.normal.dot(dir);
            if along > best.0 {
                best = (along, Some(f.normal));
            }
        }
        best.1
    };
    match shape.as_typed_shape() {
        TypedShape::Cuboid(_) | TypedShape::RoundCuboid(_) => Some(cuboid()),
        TypedShape::ConvexPolyhedron(p) => hull(p),
        TypedShape::RoundConvexPolyhedron(p) => hull(&p.inner_shape),
        TypedShape::Triangle(t) => t.normal().map(toward),
        TypedShape::Cylinder(_) => Some(toward(Vector::Y)),
        _ => None,
    }
}

/// A convex shape along a straight path, in its own frame: the hull of its two ends.
struct Swept<'a> {
    shape: &'a dyn SupportMap,
    path: Vector,
}

impl SupportMap for Swept<'_> {
    fn local_support_point(&self, dir: Vector) -> Vector {
        let p = self.shape.local_support_point(dir);
        if self.path.dot(dir) > 0.0 {
            p + self.path
        } else {
            p
        }
    }
}
