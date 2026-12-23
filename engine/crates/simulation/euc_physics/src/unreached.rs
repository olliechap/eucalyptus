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
//! The backend merges the contacts of a mesh's or a height field's triangles that face nearly one
//! way and hands on only the deepest of those over 2 cm off, so one contact stands for many. It is
//! dropped only when every part that the other shape's way meets stays apart too.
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

/// The turn from one pose to another: its axis times the angle, short of it by less than one part
/// in 3,000 up to [`MAX_TURN`], and over `MAX_TURN` for any turn well past it. No angle function:
/// `x + x³/6` for the arc sine of half of it.
pub(crate) fn turn_between(from: &Pose, to: &Pose) -> Vector {
    if from.rotation == to.rotation {
        return Vector::ZERO;
    }
    let q = to.rotation * from.rotation.inverse();
    let half = Vector::new(q.x, q.y, q.z) * if q.w < 0.0 { -2.0 } else { 2.0 };
    half * (1.0 + half.length_squared() / 24.0)
}

/// Whether the shapes stay more than `margin` apart for the whole tick, and with them every part
/// that the contact may stand for. Not if `normal`, the contact's from the first to the second, is
/// itself what keeps apart the parts that its points lie on.
pub(crate) fn stays_apart(a: &Moving, b: &Moving, normal: Vector, margin: f32) -> bool {
    let turns = a.turn.length_squared().max(b.turn.length_squared());
    let sized = (a.path - b.path).length_squared() + turns;
    // The negation also catches what is not a number, which parry's GJK panics on.
    if !sized.is_finite() || turns > MAX_TURN * MAX_TURN {
        return false;
    }
    let at = |m: &Moving| {
        let at = m.pose.inverse_transform_point(m.point);
        Aabb::new(at, at).loosened(ON_PART)
    };
    if every_pair(a, b, [&at(a), &at(b)], margin, Some(normal)) != Some(true) {
        return false;
    }
    if !in_parts(a.shape) && !in_parts(b.shape) {
        return true;
    }
    // No part in the way of the other is as good as every part apart.
    let near = [&a.way_of(b, margin), &b.way_of(a, margin)];
    every_pair(a, b, near, margin, None) != Some(false)
}

fn in_parts(shape: &dyn Shape) -> bool {
    shape.as_composite_shape().is_some() || shape.as_heightfield().is_some()
}

/// Whether every part of `a` whose box meets `near_a` stays apart from every one of `b` whose box
/// meets `near_b`, each box in its shape's frame. `None` when there is no such pair.
fn every_pair(
    a: &Moving,
    b: &Moving,
    [near_a, near_b]: [&Aabb; 2],
    margin: f32,
    not: Option<Vector>,
) -> Option<bool> {
    // What kept the last pair apart most often does the next, and saves its GJK.
    let mut last = None;
    every_part(a, near_a, &mut |part_a, pose_a| {
        every_part(b, near_b, &mut |part_b, pose_b| {
            let (Some(sa), Some(sb)) = (part_a.as_support_map(), part_b.as_support_map()) else {
                return Some(false);
            };
            let part_a = Part::new(a, part_a, sa, pose_a);
            let part_b = Part::new(b, part_b, sb, pose_b);
            let between = last.filter(|u| part_a.apart_along(&part_b, *u, margin, not));
            last = between.or_else(|| part_a.apart(&part_b, margin, not));
            Some(last.is_some())
        })
    })
}

/// Whether `f` holds for every part of the shape whose box meets `near`; `None` when it says
/// nothing of any. A contact of a mesh names one triangle only until the backend merges it with
/// its neighbours' (`contact_clustering`), so the parts are found by where they are.
fn every_part(
    m: &Moving,
    near: &Aabb,
    f: &mut dyn FnMut(&dyn Shape, &Pose) -> Option<bool>,
) -> Option<bool> {
    let mut all = None;
    let mut ask = |shape: &dyn Shape, pose: &Pose| {
        if all != Some(false) {
            all = f(shape, pose).or(all);
        }
        all != Some(false)
    };
    if let Some(composite) = m.shape.as_composite_shape() {
        for part in composite.bvh().intersect_aabb(near) {
            let mut on = true;
            composite.map_part_at(part, &mut |local, shape, _| {
                on = ask(shape, &local.map_or(m.pose, |local| m.pose * *local));
            });
            if !on {
                break;
            }
        }
    } else if let Some(field) = m.shape.as_heightfield() {
        field.map_elements_in_local_aabb(near, &mut |_, triangle| {
            ask(triangle, &m.pose);
        });
    } else {
        ask(m.shape, &m.pose);
    }
    all
}

impl Moving<'_> {
    /// How far a point within `reach` of what the body turns about can be, for the turn, from
    /// where the path alone would bring it.
    fn swing(&self, reach: f32) -> f32 {
        let turn = self.turn.length();
        (turn + 0.5 * turn * turn) * reach
    }

    /// A box, in this shape's frame, that holds all of `other` over the tick, as it moves against
    /// this one, and `margin` about it.
    fn way_of(&self, other: &Moving, margin: f32) -> Aabb {
        let start = other.shape.compute_aabb(&self.pose.inv_mul(&other.pose));
        let path = self.pose.rotation.inverse() * (other.path - self.path);
        let along = start.merged(&start.translated(path));
        // The furthest that a point of `along` is from what a body turns about.
        let reach = |of: &Moving| {
            let center = self.pose.inverse_transform_point(of.center);
            (along.center() - center).length() + along.half_extents().length()
        };
        let swing = |of: &Moving, reach: f32| match of.turn == Vector::ZERO {
            true => 0.0,
            false => of.swing(reach),
        };
        // This body's turn carries the other's swing round with it.
        let theirs = swing(other, reach(other));
        let turns = theirs + swing(self, reach(self) + theirs);
        let size = self.pose.translation.length()
            + other.pose.translation.length()
            + along.center().length()
            + along.half_extents().length();
        along.loosened(margin + turns + 8.0 * f32::EPSILON * size)
    }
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

    /// Whether the unit `u` keeps the two over `margin` apart, and is not `not`.
    fn apart_along(&self, other: &Part, u: Vector, margin: f32, not: Option<Vector>) -> bool {
        not.is_none_or(|n| u.dot(n) < SAME) && self.gap(other, u) > margin
    }

    /// A direction that keeps the two over `margin` apart for the whole tick, if one is found.
    fn apart(&self, other: &Part, margin: f32, not: Option<Vector>) -> Option<Vector> {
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
            return None;
        };
        let u = (self.pose.rotation * dir).try_normalize()?;
        let own = face(self.shape, dir).map(|n| self.pose.rotation * n);
        let theirs = face(other.shape, other.pose.rotation.inverse() * -u);
        let theirs = theirs.map(|n| -(other.pose.rotation * n));
        [Some(u), theirs, own]
            .into_iter()
            .flatten()
            .find(|u| self.apart_along(other, *u, margin, not))
    }

    /// The least distance along the unit `u` between the two over the tick, or less.
    fn gap(&self, other: &Part, u: Vector) -> f32 {
        let between = other.pose.translation - self.pose.translation;
        let (start_a, end_a, size_a) = self.reach(u);
        let (start_b, end_b, size_b) = other.reach(-u);
        let start = u.dot(between) - start_a - start_b;
        let end = u.dot(between) - end_a - end_b - u.dot(self.path - other.path);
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
