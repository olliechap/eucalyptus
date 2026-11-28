//! The precise query's timing cases by class (PHYS-34's G9, PHYS-42): the capsule placed over a
//! point of the part at a gap of 1 cm to 1 m, at origins 0 to 1,088 m. Shared by the lib test
//! `phys34_time` (the test hooks compiled in) and `faults::precise_time`, which an integration
//! test times on the build a game links (no `cfg(test)` hooks). Never in a shipped build: only
//! under `cfg(test)` or the `test-faults` feature.

use super::precise;
use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::shape::{
    Ball, Capsule, Compound, ConvexPolyhedron, Cuboid, HeightField, RoundCuboid, Shape,
    SharedShape, TriMesh,
};
use rapier3d::parry::utils::Array2;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn sym(&mut self) -> f32 {
        2.0 * self.next() - 1.0
    }
}

fn hull(rng: &mut Lcg, n: usize, s: f32) -> ConvexPolyhedron {
    let pts: Vec<Vector> = (0..n)
        .map(|_| Vector::new(rng.sym(), rng.sym(), rng.sym()).normalize() * s)
        .collect();
    ConvexPolyhedron::from_convex_hull(&pts).expect("a hull")
}

/// (name, shape, part, the top of the part over its pose).
type Class = (&'static str, Box<dyn Shape>, Option<u32>, f32);

fn classes(rng: &mut Lcg) -> Vec<Class> {
    let tri = TriMesh::new(
        vec![
            Vector::new(-2.0, 0.0, -2.0),
            Vector::new(2.0, 0.05, -1.5),
            Vector::new(0.0, -0.05, 2.0),
        ],
        vec![[0, 1, 2]],
    )
    .expect("a triangle");
    let field = HeightField::new(
        Array2::from_fn(9, 9, |i, j| ((i * 3 + j * 7) % 5) as f32 * 0.02),
        Vector::new(8.0, 1.0, 8.0),
    );
    let child = Compound::new(vec![
        (Pose::IDENTITY, SharedShape::new(Ball::new(0.1))),
        (
            Pose::from_parts(
                Vector::new(0.0, 0.0, 0.0),
                Rotation::from_axis_angle(Vector::new(0.2, 1.0, 0.1).normalize(), 0.5),
            ),
            SharedShape::new(Cuboid::new(Vector::new(1.0, 0.5, 1.0))),
        ),
    ]);
    vec![
        ("mesh triangle", Box::new(tri), Some(0), 0.05),
        ("field triangle", Box::new(field), Some(70), 0.1),
        (
            "cuboid 2 m",
            Box::new(Cuboid::new(Vector::new(1.0, 0.5, 1.0))),
            None,
            0.5,
        ),
        (
            "cuboid 40 m floor",
            Box::new(Cuboid::new(Vector::new(20.0, 0.5, 20.0))),
            None,
            0.5,
        ),
        ("hull, 10 points", Box::new(hull(rng, 10, 1.0)), None, 1.0),
        ("hull, 255 points", Box::new(hull(rng, 255, 1.5)), None, 1.5),
        ("capsule", Box::new(Capsule::new_y(0.6, 0.3)), None, 0.9),
        ("ball", Box::new(Ball::new(0.7)), None, 0.7),
        (
            "round cuboid",
            Box::new(RoundCuboid {
                inner_shape: Cuboid::new(Vector::new(0.9, 0.4, 0.9)),
                border_radius: 0.1,
            }),
            None,
            0.5,
        ),
        ("compound child cuboid", Box::new(child), Some(1), 1.2),
    ]
}

/// One class's row: (name, queries, certified, ns per query).
pub(crate) type Row = (&'static str, u32, u32, f64);

/// Times `n` queries of each class, or of the class named `only`.
pub(crate) fn run(n: u32, only: Option<&str>) -> Vec<Row> {
    let mut rng = Lcg(7);
    let capsule = Capsule::new_y(0.5, 0.35);
    let mut rows = Vec::new();
    for (name, shape, part, top) in classes(&mut rng) {
        if only.is_some_and(|o| o != name) {
            continue;
        }
        let mut rng = Lcg(11);
        let cases: Vec<(Pose, Vector)> = (0..n)
            .map(|i| {
                let o = [0.0f32, 250.0, 500.0, 1000.0, 1088.0][i as usize % 5];
                let pose2 = Pose::from_translation(Vector::new(o * 0.7, 0.0, -o * 0.7));
                let gap = 0.01 + rng.next();
                let at = pose2
                    * Vector::new(
                        0.6 * rng.sym(),
                        top + 0.85 + gap + 0.1 * rng.sym().abs(),
                        0.6 * rng.sym(),
                    );
                (pose2, at)
            })
            .collect();
        let mut certified = 0u32;
        let start = euc_kernel::Stopwatch::start();
        for (pose2, at) in &cases {
            let c = [f64::from(at.x), f64::from(at.y), f64::from(at.z)];
            let got = precise::contact_at(c, Rotation::IDENTITY, &capsule, pose2, &*shape, part);
            certified += u32::from(std::hint::black_box(got).is_some());
        }
        let ns = start.elapsed().as_nanos() as f64 / f64::from(n.max(1));
        rows.push((name, n, certified, ns));
    }
    rows
}
