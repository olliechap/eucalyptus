//! Runs the kernel over every pair of shapes for `tests/narrow_alloc.rs`, which counts allocations and
//! takes times from outside the crate. Only with `test-faults`, so never in a shipped build.

use std::hint::black_box;

use euc_math::{det, Quat, Rng, StreamId, Vec3};

use super::{contact, Convex, Hull, Placement, Scratch};

const NAMES: [&str; 7] = [
    "ball", "capsule", "box", "cylinder", "triangle", "hull 8", "hull 40",
];

/// A prism of `sides`, as a closed mesh: a hull with a many-sided face at each end.
fn prism(sides: u16) -> Hull {
    let ring = |y: f32| {
        (0..sides).map(move |i| {
            let t = f32::from(i) / f32::from(sides) * std::f32::consts::TAU;
            Vec3::new(0.5 * det::sin(t), y, 0.5 * det::cos(t))
        })
    };
    let vertices: Vec<Vec3> = ring(0.5).chain(ring(-0.5)).collect();
    let mut triangles = Vec::new();
    for i in 0..sides {
        let j = (i + 1) % sides;
        triangles.push([i, sides + i, sides + j]);
        triangles.push([i, sides + j, j]);
        if i > 1 {
            triangles.push([0, i - 1, i]);
            triangles.push([sides, sides + i, sides + i - 1]);
        }
    }
    Hull::new(&vertices, &triangles).unwrap()
}

fn shapes<'a>(small: &'a Hull, large: &'a Hull) -> [Convex<'a>; 7] {
    [
        Convex::Sphere { radius: 0.5 },
        Convex::Capsule {
            half_height: 0.5,
            radius: 0.3,
        },
        Convex::Box {
            half_extents: Vec3::new(0.5, 0.5, 0.5),
        },
        Convex::Cylinder {
            half_height: 0.5,
            radius: 0.5,
        },
        Convex::Triangle([
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, -1.0),
        ]),
        Convex::Hull(small),
        Convex::Hull(large),
    ]
}

/// Places near each other: resting flat, resting turned, and any way round.
fn places(count: usize) -> Vec<(Placement, Placement)> {
    let mut rng = Rng::stream(1, StreamId(0));
    (0..count)
        .map(|i| {
            let mut c = || rng.f32() * 2.0 - 1.0;
            let mut turn = Quat {
                x: c(),
                y: c(),
                z: c(),
                w: c(),
            };
            let there = match i % 3 {
                0 => {
                    turn = Quat::IDENTITY;
                    Vec3::new(c() * 0.3, 0.99, c() * 0.3)
                }
                1 => {
                    (turn.x, turn.z) = (0.0, 0.0);
                    Vec3::new(c() * 0.3, 0.995, c() * 0.3)
                }
                _ => Vec3::new(c(), c(), c()),
            };
            let at = |position, rotation| Placement { position, rotation };
            (at(Vec3::ZERO, Quat::IDENTITY), at(there, turn))
        })
        .collect()
}

/// A run of contacts of one pair of kinds, which says how many touched.
pub type Run<'a> = &'a mut dyn FnMut() -> usize;

/// Calls `each` for every pair of kinds with their names and two runs of contacts, one of shapes
/// resting on each other and one of shapes lying any way round. A run does `count` contacts. Returns
/// how many overlap searches ended with a push not proven the least, and the widest any was off.
pub fn every_pair(count: usize, each: &mut dyn FnMut(&str, &str, [Run<'_>; 2])) -> (u64, f64) {
    let (small, large) = (prism(4), prism(20));
    let shapes = shapes(&small, &large);
    let places = places(3 * count);
    let half = |any: bool| -> Vec<(Placement, Placement)> {
        let kept = places
            .iter()
            .enumerate()
            .filter(|(i, _)| (i % 3 == 2) == any);
        kept.map(|(_, p)| *p).take(count).collect()
    };
    let (resting, any) = (half(false), half(true));
    let (mut one, mut two) = (Scratch::new(), Scratch::new());
    let run = |a: &Convex<'_>, b: &Convex<'_>, at: &[(Placement, Placement)], s: &mut Scratch| {
        at.iter()
            .filter_map(|(pa, pb)| black_box(contact(a, pa, b, pb, 0.02, s)))
            .filter(|c| !c.points().is_empty())
            .count()
    };
    for (kb, b) in shapes.iter().enumerate() {
        for (ka, a) in shapes.iter().enumerate() {
            each(
                NAMES[ka],
                NAMES[kb],
                [&mut || run(a, b, &resting, &mut one), &mut || {
                    run(a, b, &any, &mut two)
                }],
            );
        }
    }
    let (one, two) = (one.unproven(), two.unproven());
    (one.count + two.count, one.worst.max(two.worst))
}
