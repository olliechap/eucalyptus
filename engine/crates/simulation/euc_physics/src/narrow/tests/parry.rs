//! parry's own contact against the kernel's, each disagreement judged by the reference.

use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::parry::query as pq;
use rapier3d::parry::shape::{Ball, Capsule, ConvexPolyhedron, Cuboid, Cylinder, Shape, Triangle};

use super::matrix::{count, hulls, random_pair, random_shape, KINDS};
use super::reference::{least_push, push, Ref};
use super::*;

fn vector(p: Vec3) -> Vector {
    Vector::new(p.x, p.y, p.z)
}

fn pose(at: &Placement) -> Pose {
    let q = at.rotation;
    Pose::from_parts(
        vector(at.position),
        Rotation::from_xyzw(q.x, q.y, q.z, q.w).normalize(),
    )
}

fn parrys(shape: &Convex<'_>) -> Box<dyn Shape> {
    match shape {
        Convex::Sphere { radius } => Box::new(Ball::new(*radius)),
        Convex::Capsule {
            half_height,
            radius,
        } => Box::new(Capsule::new_y(*half_height, *radius)),
        Convex::Box { half_extents } => Box::new(Cuboid::new(vector(*half_extents))),
        Convex::Cylinder {
            half_height,
            radius,
        } => Box::new(Cylinder::new(*half_height, *radius)),
        Convex::Triangle(t) => {
            let [a, b, c] = t.map(vector);
            Box::new(Triangle::new(a, b, c))
        }
        Convex::Hull(h) => {
            let points: Vec<Vector> = h.vertices.iter().map(|p| vector(*p)).collect();
            Box::new(ConvexPolyhedron::from_convex_hull(&points).unwrap())
        }
    }
}

/// How far a gap and normal are from the truth: the normal's plane must hold the shapes the gap apart,
/// and an overlap's push must be the least.
fn wrong(a: &Ref, b: &Ref, normal: V, gap: f64) -> f64 {
    let held = -push(a, b, normal);
    let worst = (gap - held).abs();
    if held < 0.0 {
        worst.max(-held - least_push(a, b).0.max(0.0))
    } else {
        worst
    }
}

/// Apart from the kernel's by more than this, metres of gap or of the unit normal's chord, is a
/// disagreement.
const AGREE_GAP: f64 = 1e-4;
const AGREE_NORMAL: f64 = 1e-2;
/// What the kernel may be off the truth where they disagree.
const BAR: f64 = 2e-6;

#[test]
fn where_parry_disagrees_the_reference_sides_with_the_kernel() {
    let mut rng = Rng::stream(21, StreamId(0));
    let hulls = hulls(&mut rng);
    let mut scratch = Scratch::new();
    let mut lost = Vec::new();
    let (mut compared, mut disagreed) = (0, 0);
    println!(
        "pair: compared, disagree (none found, gap, normal only a tie), parry's worst error m"
    );
    for (kb, second) in KINDS.iter().enumerate() {
        for (ka, first) in KINDS.iter().enumerate().take(kb + 1) {
            let (mut n, mut none, mut off, mut ties) = (0, 0, 0, 0);
            let mut worst = 0.0f64;
            for _ in 0..count(200) {
                let a = random_shape(&mut rng, ka, &hulls);
                let b = random_shape(&mut rng, kb, &hulls);
                let (at_a, at_b) = random_pair(&mut rng, &a, &b, Vec3::ZERO);
                let Some(c) = contact(&a, &at_a, &b, &at_b, 0.1, &mut scratch) else {
                    continue;
                };
                n += 1;
                let (ra, rb) = (
                    Ref::new(&a, &at_a, Vec3::ZERO),
                    Ref::new(&b, &at_b, Vec3::ZERO),
                );
                let ours = (V::of(c.normal), f64::from(gap(&c)));
                let theirs = pq::contact(
                    &pose(&at_a),
                    parrys(&a).as_ref(),
                    &pose(&at_b),
                    parrys(&b).as_ref(),
                    0.1,
                );
                let error = wrong(&ra, &rb, ours.0, ours.1);
                let judged = match theirs {
                    Ok(Some(p)) => {
                        let normal = V::of(vec3(p.normal1.x, p.normal1.y, p.normal1.z));
                        let dist = f64::from(p.dist);
                        if (dist - ours.1).abs() <= AGREE_GAP
                            && (normal - ours.0).len() <= AGREE_NORMAL
                        {
                            continue;
                        }
                        let theirs = wrong(&ra, &rb, normal, dist);
                        if theirs <= AGREE_GAP {
                            // Two ways out as short as each other.
                            ties += 1;
                        } else {
                            off += 1;
                            worst = worst.max(theirs);
                        }
                        theirs
                    }
                    Ok(None) | Err(_) => {
                        // Either side of the prediction's edge is a matter of rounding.
                        if ours.1 > 0.1 - AGREE_GAP {
                            continue;
                        }
                        none += 1;
                        f64::INFINITY
                    }
                };
                disagreed += 1;
                if error > BAR || error > judged.max(BAR) {
                    lost.push(format!("{ours:?} is off {error:e}, parry {judged:e}: {a:?} {at_a:?} {b:?} {at_b:?}"));
                }
            }
            compared += n;
            if none + off + ties > 0 {
                println!(
                    "{:>9} {:>9}: {n}, {} ({none}, {off}, {ties}), {worst:.1e}",
                    first,
                    second,
                    none + off + ties
                );
            }
        }
    }
    println!("{disagreed} disagreements of {compared}");
    for l in lost.iter().take(5) {
        println!("{l}");
    }
    assert!(lost.is_empty(), "{} go against the kernel", lost.len());
}
