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

/// PHYS-29's triangle cap at registration (`reviews/phys29-plan-review.md`, D5): a triangle
/// mesh's or height field's triangle with an edge over `euc_physics_format::MAX_TRIANGLE_EDGE_M`,
/// by the same check the cooker makes, here for every collider in every build.
pub(crate) fn check_triangles(
    shape: &dyn rapier3d::parry::shape::Shape,
) -> Result<(), euc_physics_format::TriangleTooLarge> {
    use euc_physics_format::{check_triangle, TriangleAt};
    let v = |p: rapier3d::math::Vector| [p.x, p.y, p.z];
    if let Some(mesh) = shape.as_trimesh() {
        for i in 0..mesh.num_triangles() as u32 {
            let t = mesh.triangle(i);
            check_triangle([v(t.a), v(t.b), v(t.c)], TriangleAt::Mesh(i))?;
        }
    } else if let Some(field) = shape.as_heightfield() {
        // No cell can be over the cap when one spanning the whole height range is not.
        let b = field.root_aabb();
        let d = [field.cell_width(), b.maxs.y - b.mins.y, field.cell_height()].map(f64::from);
        if (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
            <= f64::from(euc_physics_format::MAX_TRIANGLE_EDGE_M)
        {
            return Ok(());
        }
        // parry's `nrows` and `ncols` count cells, not samples.
        for row in 0..field.nrows() {
            for col in 0..field.ncols() {
                let (a, b) = field.triangles_at(row, col);
                let at = TriangleAt::Cell {
                    row: row as u32,
                    col: col as u32,
                };
                for t in [a, b].into_iter().flatten() {
                    check_triangle([v(t.a), v(t.b), v(t.c)], at)?;
                }
            }
        }
    }
    Ok(())
}

/// Every cap a collider's shape must meet at registration: PHYS-24's hulls, PHYS-29's
/// triangles. The error's text is what `attach_collider` logs and returns.
pub(crate) fn check_caps(shape: &dyn rapier3d::parry::shape::Shape) -> Result<(), String> {
    check_hulls(shape).map_err(|e| e.to_string())?;
    check_triangles(shape).map_err(|e| e.to_string())
}

/// How far from the physics origin contacts are measured (PHYS-24's S5 and PHYS-29's rows run
/// world offsets up to 1 km): a collider reaching past it draws a load-time warning (S8). Not a
/// setting: it is what the rows measured.
pub(crate) const WORLD_EXTENT_M: f32 = 1000.0;

/// Whether `aabb` (physics frame) reaches past [`WORLD_EXTENT_M`] on any axis.
pub(crate) fn beyond_world_extent(aabb: &rapier3d::parry::bounding_volume::Aabb) -> bool {
    (0..3).any(|i| aabb.mins[i] < -WORLD_EXTENT_M || aabb.maxs[i] > WORLD_EXTENT_M)
}
