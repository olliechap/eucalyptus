//! Conversions between `euc_math` and the backend's math types. Crate-private: no backend type
//! crosses the public API.

use euc_math::{Quat, Vec3};
use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::shape::SharedShape;
use rapier3d::parry::utils::Array2;

use crate::types::{PhysicsError, ShapeRef};

pub(crate) fn v3(v: Vec3) -> Vector {
    Vector::new(v.x, v.y, v.z)
}

pub(crate) fn m3(v: Vector) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

pub(crate) fn rot(q: Quat) -> Rotation {
    Rotation::from_xyzw(q.x, q.y, q.z, q.w)
}

pub(crate) fn mquat(r: Rotation) -> Quat {
    Quat {
        x: r.x,
        y: r.y,
        z: r.z,
        w: r.w,
    }
}

pub(crate) fn pose(translation: Vec3, rotation: Quat) -> Pose {
    Pose::from_parts(v3(translation), rot(rotation))
}

fn positive(name: &str, value: f32) -> Result<f32, PhysicsError> {
    if value.is_finite() && value > 0.0 {
        Ok(value)
    } else {
        Err(PhysicsError::InvalidShape(format!(
            "{name} must be positive and finite, found {value}"
        )))
    }
}

fn non_negative(name: &str, value: f32) -> Result<f32, PhysicsError> {
    if value.is_finite() && value >= 0.0 {
        Ok(value)
    } else {
        Err(PhysicsError::InvalidShape(format!(
            "{name} must be zero or more and finite, found {value}"
        )))
    }
}

fn finite_points(name: &str, points: &[Vec3]) -> Result<Vec<Vector>, PhysicsError> {
    points
        .iter()
        .map(|p| {
            if p.x.is_finite() && p.y.is_finite() && p.z.is_finite() {
                Ok(v3(*p))
            } else {
                Err(PhysicsError::InvalidShape(format!(
                    "{name} has a non-finite point"
                )))
            }
        })
        .collect()
}

/// Builds a backend shape. Rejects every degenerate or non-finite input instead of panicking.
pub(crate) fn shared_shape(shape: &ShapeRef) -> Result<SharedShape, PhysicsError> {
    match shape {
        ShapeRef::Sphere { radius } => Ok(SharedShape::ball(positive("radius", *radius)?)),
        ShapeRef::Capsule {
            half_height,
            radius,
        } => Ok(SharedShape::capsule_y(
            non_negative("half_height", *half_height)?,
            positive("radius", *radius)?,
        )),
        ShapeRef::Box { half_extents } => Ok(SharedShape::cuboid(
            positive("half_extents.x", half_extents.x)?,
            positive("half_extents.y", half_extents.y)?,
            positive("half_extents.z", half_extents.z)?,
        )),
        ShapeRef::Cylinder {
            half_height,
            radius,
        } => Ok(SharedShape::cylinder(
            positive("half_height", *half_height)?,
            positive("radius", *radius)?,
        )),
        ShapeRef::ConvexHull { points } => {
            if points.len() < 4 {
                return Err(PhysicsError::InvalidShape(format!(
                    "convex hull needs at least 4 points, found {}",
                    points.len()
                )));
            }
            let points = finite_points("convex hull", points)?;
            SharedShape::convex_hull(&points).ok_or_else(|| {
                PhysicsError::InvalidShape("convex hull points are flat or degenerate".into())
            })
        }
        ShapeRef::TriMesh { vertices, indices } => {
            if vertices.len() < 3 || indices.is_empty() {
                return Err(PhysicsError::InvalidShape(
                    "triangle mesh needs at least one triangle".into(),
                ));
            }
            let count = vertices.len() as u64;
            if let Some(bad) = indices.iter().flatten().find(|i| u64::from(**i) >= count) {
                return Err(PhysicsError::InvalidShape(format!(
                    "triangle index {bad} is past the {count} vertices"
                )));
            }
            let vertices = finite_points("triangle mesh", vertices)?;
            SharedShape::trimesh(vertices, indices.clone())
                .map_err(|err| PhysicsError::InvalidShape(format!("triangle mesh: {err:?}")))
        }
        ShapeRef::HeightField {
            rows,
            cols,
            heights,
            scale,
        } => {
            let (rows, cols) = (*rows as usize, *cols as usize);
            if rows < 2 || cols < 2 {
                return Err(PhysicsError::InvalidShape(format!(
                    "height field needs at least 2 x 2 samples, found {rows} x {cols}"
                )));
            }
            if heights.len() != rows * cols {
                return Err(PhysicsError::InvalidShape(format!(
                    "height field has {} heights for {rows} x {cols} samples",
                    heights.len()
                )));
            }
            if heights.iter().any(|h| !h.is_finite()) {
                return Err(PhysicsError::InvalidShape(
                    "height field has a non-finite height".into(),
                ));
            }
            let scale = Vector::new(
                positive("scale.x", scale.x)?,
                positive("scale.y", scale.y)?,
                positive("scale.z", scale.z)?,
            );
            // Column-major for the backend.
            let mut data = vec![0.0; rows * cols];
            for r in 0..rows {
                for c in 0..cols {
                    data[r + c * rows] = heights[r * cols + c];
                }
            }
            Ok(SharedShape::heightfield(
                Array2::new(rows, cols, data),
                scale,
            ))
        }
        ShapeRef::Cooked(cooked) => crate::cooked::backend_shape(cooked),
    }
}

/// PHYS-24's hull cap at registration (`reviews/phys24-plan-review.md`, Addendum 3, T5 and T8):
/// a hull, alone or as a compound's part, over `euc_physics_format::MAX_HULL_HALF_EXTENT_M`.
/// The same check the cooker makes, here for every collider, cooked or built from a
/// `ShapeRef`, in every build.
pub(crate) fn check_hulls(
    shape: &dyn rapier3d::parry::shape::Shape,
) -> Result<(), euc_physics_format::HullTooLarge> {
    fn one(
        shape: &dyn rapier3d::parry::shape::Shape,
        part: Option<usize>,
    ) -> Result<(), euc_physics_format::HullTooLarge> {
        let points = |h: &rapier3d::parry::shape::ConvexPolyhedron| {
            h.points()
                .iter()
                .map(|p| [p.x, p.y, p.z])
                .collect::<Vec<_>>()
        };
        if let Some(h) = shape.as_convex_polyhedron() {
            return euc_physics_format::check_hull(points(h), part);
        }
        if let Some(h) = shape.as_round_convex_polyhedron() {
            let half_extent =
                euc_physics_format::hull_half_extent(points(&h.inner_shape)) + h.border_radius;
            if half_extent > euc_physics_format::MAX_HULL_HALF_EXTENT_M || half_extent.is_nan() {
                return Err(euc_physics_format::HullTooLarge { part, half_extent });
            }
        }
        Ok(())
    }
    match shape.as_compound() {
        Some(c) => c
            .shapes()
            .iter()
            .enumerate()
            .try_for_each(|(i, (_, s))| one(&**s, Some(i))),
        None => one(shape, None),
    }
}

/// A composite collider's parts, and a hull's points, are queried in the shape's own frame
/// until PHYS-29's rebase, and lose about 2.9e-7 m of contact accuracy per metre from its
/// origin (`ci-logs/phys24-cuboid-clip.md`): past this distance a load-time warning names it.
pub(crate) const COMPOSITE_WARN_M: f32 = 35.0;

/// How far a triangle mesh, height field, compound or hull reaches from its own origin (the
/// farthest corner of its local AABB), or `None` for any other shape. A small hull far from its
/// own origin, as a level-chunk export leaves it, has the same effect as a large composite
/// (PR #443's review, F3).
pub(crate) fn composite_reach(shape: &dyn rapier3d::parry::shape::Shape) -> Option<f32> {
    if shape.as_trimesh().is_none()
        && shape.as_heightfield().is_none()
        && shape.as_compound().is_none()
        && shape.as_convex_polyhedron().is_none()
        && shape.as_round_convex_polyhedron().is_none()
    {
        return None;
    }
    let aabb = shape.compute_local_aabb();
    let far = |lo: f32, hi: f32| lo.abs().max(hi.abs());
    let (x, y, z) = (
        far(aabb.mins.x, aabb.maxs.x),
        far(aabb.mins.y, aabb.maxs.y),
        far(aabb.mins.z, aabb.maxs.z),
    );
    Some((x * x + y * y + z * z).sqrt())
}
