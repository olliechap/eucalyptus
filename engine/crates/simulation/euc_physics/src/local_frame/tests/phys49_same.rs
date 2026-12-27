//! PHYS-49: `core_contact` answers the same, bit for bit, whether or not parry's query on the
//! whole capsule is made before PHYS-31's band answers.

use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::query as pq;
use rapier3d::parry::shape::{
    Capsule, Compound, ConvexPolyhedron, Cuboid, HalfSpace, HeightField, RoundConvexPolyhedron,
    RoundCuboid, Shape, SharedShape, TriMesh, Triangle,
};
use rapier3d::parry::utils::Array2;

const PLACES: u32 = 3000;

/// Every flat-faced shape, and a compound with a round part, which the band does not take.
fn shapes() -> Vec<(&'static str, Box<dyn Shape>)> {
    let half = Vector::new(1.2, 0.5, 0.8);
    let points = [
        Vector::new(-1.0, -0.8, -1.0),
        Vector::new(1.2, -1.0, -0.9),
        Vector::new(0.9, -0.7, 1.1),
        Vector::new(-1.1, -0.9, 0.8),
        Vector::new(0.1, 1.0, 0.2),
        Vector::new(-0.3, 0.6, -0.9),
    ];
    let hull = ConvexPolyhedron::from_convex_hull(&points).expect("a hull");
    let round = RoundConvexPolyhedron {
        inner_shape: hull.clone(),
        border_radius: 0.05,
    };
    let beside = |x: f32| Pose::from_translation(Vector::new(x, 0.0, 0.0));
    let slab = || SharedShape::cuboid(0.7, 0.5, 0.8);
    let hulls = SharedShape::new(hull.clone());
    let corners = [(-2.0, -2.0), (2.0, -2.0), (2.0, 2.0), (-2.0, 2.0)];
    let bent = corners.map(|(x, z)| Vector::new(x, 0.2 * x * z * 0.25, z));
    let mesh = TriMesh::new(bent.to_vec(), vec![[0, 2, 1], [0, 3, 2]]).expect("a mesh");
    let hills = Array2::new(5, 5, (0..25).map(|i| ((i * 7) % 5) as f32 * 0.2).collect());
    vec![
        ("cuboid", Box::new(Cuboid::new(half))),
        ("hull", Box::new(hull)),
        (
            "round cuboid",
            Box::new(RoundCuboid {
                inner_shape: Cuboid::new(half),
                border_radius: 0.05,
            }),
        ),
        ("round hull", Box::new(round)),
        (
            "triangle",
            Box::new(Triangle::new(points[1], points[3], points[4])),
        ),
        (
            "two boxes",
            Box::new(Compound::new(vec![
                (beside(-0.7), slab()),
                (beside(0.7), slab()),
            ])),
        ),
        (
            "a box and a hull",
            Box::new(Compound::new(vec![
                (beside(-0.7), slab()),
                (beside(0.9), hulls),
            ])),
        ),
        (
            "a box and a ball",
            Box::new(Compound::new(vec![
                (beside(-0.7), slab()),
                (beside(0.7), SharedShape::ball(0.6)),
            ])),
        ),
        ("mesh", Box::new(mesh)),
        (
            "height field",
            Box::new(HeightField::new(hills, Vector::new(4.0, 1.0, 4.0))),
        ),
        ("half-space", Box::new(HalfSpace::new(Vector::Y))),
    ]
}

fn bits(c: Option<pq::Contact>) -> Option<([u32; 13], u32)> {
    c.map(|c| {
        let v = |v: Vector| v.to_array().map(f32::to_bits);
        let (p, q, m, n) = (v(c.point1), v(c.point2), v(c.normal1), v(c.normal2));
        let mut all = [c.dist.to_bits(); 13];
        for (to, from) in all.iter_mut().zip([p, q, m, n].into_iter().flatten()) {
            *to = from;
        }
        (all, c.subshape2)
    })
}

#[test]
fn the_band_answers_the_same_without_the_whole_capsules_query() {
    let capsule = Capsule::new_y(0.55, 0.33);
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |most: f32| {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        ((s >> 40) as f32 / (1u32 << 23) as f32 - 1.0) * most
    };
    let mut other = Vec::new();
    for (name, shape) in shapes() {
        let (mut banded, mut differ) = (0, 0);
        for i in 0..PLACES {
            let far = if i % 2 == 0 { 0.0 } else { 500.0 };
            let turn = match i % 3 {
                0 => Vector::ZERO,
                1 => Vector::new(0.0, next(3.0), 0.0),
                _ => Vector::new(next(2.0), next(2.0), next(2.0)),
            };
            let pose2 = Pose::from_parts(
                Vector::new(far, 0.0, -far),
                Rotation::from_scaled_axis(turn),
            );
            let off = Vector::new(next(2.0), next(1.8), next(2.0));
            let at = Pose::from_translation(pose2.translation + off);
            let ask = || crate::query::core_contact(&at, &capsule, &pose2, &*shape, 0.04);
            let before = crate::faults::bands();
            let new = ask();
            banded += u32::from(crate::faults::bands() > before);
            let was = crate::faults::set_probe_off(true);
            let old = ask();
            crate::faults::set_probe_off(was);
            if bits(new) != bits(old) {
                differ += 1;
                println!("{name} {i}: {new:?}\n  {old:?}");
            }
        }
        println!("{name}: {banded} of {PLACES} by the band, {differ} differ");
        if differ > 0 {
            other.push((name, differ));
        }
        if !["half-space", "a box and a ball"].contains(&name) {
            assert!(banded > PLACES / 30, "{name}: {banded}");
        }
    }
    assert!(other.is_empty(), "{other:?}");
}
