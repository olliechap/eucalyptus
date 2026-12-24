//! The kernel against closed forms, an `f64` reference that shares none of its searches, and parry.

use euc_math::{Quat, Rng, StreamId, Vec3};

use super::midphase::Patch;
use super::surface::SurfaceError;
use super::*;

mod closed_forms;
mod composite_bits;
mod composites;
mod edges;
mod hulls;
mod matrix;
mod parry;
mod points;
mod reference;

const TAU: f32 = std::f32::consts::TAU;

fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn at(x: f32, y: f32, z: f32) -> Placement {
    Placement {
        position: vec3(x, y, z),
        rotation: Quat::IDENTITY,
    }
}

fn turned(x: f32, y: f32, z: f32, axis: Vec3, angle: f32) -> Placement {
    Placement {
        position: vec3(x, y, z),
        rotation: Quat::from_axis_angle(axis, angle),
    }
}

fn boxed(x: f32, y: f32, z: f32) -> Convex<'static> {
    Convex::Box {
        half_extents: vec3(x, y, z),
    }
}

fn ball(radius: f32) -> Convex<'static> {
    Convex::Sphere { radius }
}

fn capsule(half_height: f32, radius: f32) -> Convex<'static> {
    Convex::Capsule {
        half_height,
        radius,
    }
}

fn cylinder(half_height: f32, radius: f32) -> Convex<'static> {
    Convex::Cylinder {
        half_height,
        radius,
    }
}

fn find(
    a: &Convex<'_>,
    at_a: &Placement,
    b: &Convex<'_>,
    at_b: &Placement,
    prediction: f32,
) -> Option<Contact> {
    contact(a, at_a, b, at_b, prediction, &mut Scratch::new())
}

/// The least gap of a contact's points.
fn gap(c: &Contact) -> f32 {
    c.points().iter().map(|p| p.gap).fold(f32::MAX, f32::min)
}

fn between(rng: &mut Rng, low: f32, high: f32) -> f32 {
    low + (high - low) * rng.f32()
}

fn direction(rng: &mut Rng) -> Vec3 {
    loop {
        let d = vec3(
            between(rng, -1.0, 1.0),
            between(rng, -1.0, 1.0),
            between(rng, -1.0, 1.0),
        );
        if d.length() > 0.1 && d.length() < 1.0 {
            return d * (1.0 / d.length());
        }
    }
}

/// The hull of some points, by parry's hull builder.
fn hull_of(points: &[Vec3]) -> Hull {
    use rapier3d::math::Vector;
    let points: Vec<Vector> = points.iter().map(|p| Vector::new(p.x, p.y, p.z)).collect();
    let (vertices, triangles) = rapier3d::parry::transformation::convex_hull(&points);
    let vertices: Vec<Vec3> = vertices.iter().map(|p| vec3(p.x, p.y, p.z)).collect();
    let triangles: Vec<[u16; 3]> = triangles.iter().map(|t| t.map(|i| i as u16)).collect();
    Hull::new(&vertices, &triangles).unwrap()
}

/// The hull of points on an ellipsoid.
fn round_hull(rng: &mut Rng, count: usize, size: Vec3) -> Hull {
    let points: Vec<Vec3> = (0..count)
        .map(|_| {
            let d = direction(rng);
            vec3(d.x * size.x, d.y * size.y, d.z * size.z)
        })
        .collect();
    hull_of(&points)
}

/// A box's corners and its twelve triangles.
fn box_mesh(h: Vec3) -> (Vec<Vec3>, Vec<[u16; 3]>) {
    let corners = (0..8)
        .map(|i| {
            let s = |bit: usize, size: f32| if i >> bit & 1 == 1 { size } else { -size };
            vec3(s(0, h.x), s(1, h.y), s(2, h.z))
        })
        .collect();
    let quads: [[u16; 4]; 6] = [
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 2, 3, 1],
        [4, 5, 7, 6],
    ];
    let triangles = quads
        .iter()
        .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
        .collect();
    (corners, triangles)
}

fn box_hull(h: Vec3) -> Hull {
    let (corners, triangles) = box_mesh(h);
    Hull::new(&corners, &triangles).unwrap()
}
