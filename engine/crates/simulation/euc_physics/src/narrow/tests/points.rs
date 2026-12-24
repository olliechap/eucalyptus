//! Contact points: how many, where, which ones are kept, and that their ids last.

use super::reference::{judge, Ref};
use super::*;

fn ids(c: &Contact) -> Vec<[FeatureId; 2]> {
    c.points().iter().map(|p| p.feature).collect()
}

/// The area the points span, seen along the normal.
fn area(c: &Contact) -> f32 {
    let p: Vec<Vec3> = c.points().iter().map(|p| p.on_a).collect();
    let mut most = 0.0f32;
    for order in [[0, 1, 2, 3], [0, 2, 1, 3], [0, 1, 3, 2]] {
        let q = order.map(|i| p[i % p.len()]);
        most = most.max((q[2] - q[0]).cross(q[3] - q[1]).length() * 0.5);
    }
    most
}

#[test]
fn a_face_on_a_face_is_held_at_the_corners_of_what_they_share() {
    let ground = boxed(2.0, 0.5, 2.0);
    let cube = boxed(0.5, 0.5, 0.5);
    // Wholly on: the cube's own corners.
    let c = find(
        &ground,
        &at(0.0, 0.0, 0.0),
        &cube,
        &at(0.3, 0.99, 0.1),
        0.02,
    )
    .unwrap();
    assert_eq!(c.points().len(), 4);
    assert!((area(&c) - 1.0).abs() < 1e-5);
    // Hanging over an edge by 0.3: what is left is 0.7 by 1.
    let c = find(
        &ground,
        &at(0.0, 0.0, 0.0),
        &cube,
        &at(1.8, 0.99, 0.0),
        0.02,
    )
    .unwrap();
    assert!((area(&c) - 0.7).abs() < 1e-5, "{}", area(&c));
    // Turned an eighth on one its own size: an octagon, whose largest four corners are a square.
    let c = find(
        &cube,
        &at(0.0, 0.0, 0.0),
        &cube,
        &turned(0.0, 0.99, 0.0, vec3(0.0, 1.0, 0.0), TAU / 8.0),
        0.02,
    )
    .unwrap();
    assert_eq!(c.points().len(), 4);
    let across = 0.5 / (TAU / 16.0).cos();
    assert!((area(&c) - 2.0 * across * across).abs() < 1e-5);
}

#[test]
fn a_cylinders_end_is_held_by_four_points_of_its_rim() {
    let ground = boxed(2.0, 0.5, 2.0);
    let c = find(
        &ground,
        &at(0.0, 0.0, 0.0),
        &cylinder(1.0, 0.5),
        &at(0.0, 1.49, 0.0),
        0.02,
    )
    .unwrap();
    assert_eq!(c.points().len(), 4);
    for p in c.points() {
        assert!((vec3(p.on_b.x, 0.0, p.on_b.z).length() - 0.5).abs() < 1e-6);
    }
    // A square in the circle.
    assert!((area(&c) - 0.5).abs() < 1e-4, "{}", area(&c));
}

#[test]
fn only_points_within_the_prediction_are_kept_and_the_nearest_always_is() {
    let ground = boxed(5.0, 0.5, 5.0);
    let cube = boxed(0.5, 0.5, 0.5);
    let lean = 0.05f32;
    let under = 0.5 * (lean.sin() + lean.cos());
    let place = turned(0.0, 0.5 + under + 0.01, 0.0, vec3(0.0, 0.0, 1.0), lean);
    let count = |within: f32| {
        find(&ground, &at(0.0, 0.0, 0.0), &cube, &place, within).map(|c| {
            assert!((gap(&c) - 0.01).abs() < 1e-6);
            assert!(c.points().iter().all(|p| p.gap <= within));
            c.points().len()
        })
    };
    // The far edge is sin 0.05 = 0.05 m higher.
    assert_eq!(count(0.0099), None);
    assert_eq!(count(0.0101), Some(2));
    assert_eq!(count(0.0599), Some(2));
    assert_eq!(count(0.0601), Some(4));
}

/// The solver starts each point from last tick's impulse by its ids, so a resting or sliding contact
/// must keep them through the jitter of a settling body.
#[test]
fn ids_last_while_the_same_parts_touch() {
    let mut rng = Rng::stream(9, StreamId(0));
    let hull = box_hull(vec3(0.5, 0.5, 0.5));
    let ground = boxed(4.0, 0.5, 4.0);
    let shapes = [
        (boxed(0.5, 0.5, 0.5), 0.5, 4),
        (Convex::Hull(&hull), 0.5, 4),
        (cylinder(0.5, 0.5), 0.5, 4),
    ];
    for (shape, half, held) in shapes {
        let mut first = None;
        for tick in 0..400 {
            // Sliding a centimetre a tick, turning, and rocking and sinking by less than a tenth of a
            // millimetre.
            let rock = Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, 1e-4));
            let spin = Quat::from_axis_angle(vec3(0.0, 1.0, 0.0), 0.002 * tick as f32);
            let place = Placement {
                position: vec3(
                    -2.0 + 0.01 * tick as f32,
                    0.5 + half + between(&mut rng, -1e-4, 0.0),
                    0.3,
                ),
                rotation: rock * spin,
            };
            let c = find(&ground, &at(0.0, 0.0, 0.0), &shape, &place, 0.02).unwrap();
            assert_eq!(c.points().len(), held);
            let mut unique = ids(&c);
            unique.dedup();
            assert_eq!(unique.len(), held, "each point has its own ids");
            // A cylinder's end has no corners, so which four of its sixteen points are kept may change
            // as it rocks.
            if !matches!(shape, Convex::Cylinder { .. }) {
                assert_eq!(&ids(&c), first.get_or_insert(ids(&c)), "tick {tick}");
            }
        }
    }
}

#[test]
fn the_answer_does_not_depend_on_where_the_pair_is() {
    let mut rng = Rng::stream(10, StreamId(0));
    let hulls = super::matrix::hulls(&mut rng);
    let mut same = 0;
    for _ in 0..300 {
        let kinds = [
            between(&mut rng, 0.0, 6.99) as usize,
            between(&mut rng, 0.0, 6.99) as usize,
        ];
        let [a, b] = kinds.map(|k| super::matrix::random_shape(&mut rng, k, &hulls));
        let (at_a, at_b) = super::matrix::random_pair(&mut rng, &a, &b, Vec3::ZERO);
        // Whole steps of a power of two move both by exactly as much.
        let quantum = |p: Placement, by: Vec3| Placement {
            position: vec3(
                (p.position.x * 4096.0).round() / 4096.0,
                (p.position.y * 4096.0).round() / 4096.0,
                (p.position.z * 4096.0).round() / 4096.0,
            ) + by,
            ..p
        };
        let far = vec3(1024.0, -512.0, 1000.0);
        let here = find(
            &a,
            &quantum(at_a, Vec3::ZERO),
            &b,
            &quantum(at_b, Vec3::ZERO),
            0.1,
        );
        let there = find(&a, &quantum(at_a, far), &b, &quantum(at_b, far), 0.1);
        assert_eq!(here, there, "the same bits a kilometre out");
        same += usize::from(here.is_some());
    }
    assert!(same > 100, "{same}");
}

#[test]
fn either_order_finds_the_same_gap_and_the_opposite_normal() {
    let mut rng = Rng::stream(11, StreamId(0));
    let hulls = super::matrix::hulls(&mut rng);
    for case in 0..2000 {
        let kinds = [case % 7, case / 7 % 7];
        let [a, b] = kinds.map(|k| super::matrix::random_shape(&mut rng, k, &hulls));
        let (at_a, at_b) = super::matrix::random_pair(&mut rng, &a, &b, Vec3::ZERO);
        let one = find(&a, &at_a, &b, &at_b, 10.0).unwrap();
        let two = find(&b, &at_b, &a, &at_a, 10.0).unwrap();
        // Two faces may be equally near within `FACE_FIRST`, so only the gap must agree.
        assert!((gap(&one) - gap(&two)).abs() < 2e-6, "{a:?} {b:?}");
        if gap(&one) > 0.01 {
            assert!((one.normal + two.normal).length() < 1e-3, "{a:?} {b:?}");
        }
    }
}

/// Scratch carries nothing from one contact to the next, and a run is the same bits every time.
#[test]
fn a_used_scratch_changes_nothing() {
    let mut rng = Rng::stream(12, StreamId(0));
    let hulls = super::matrix::hulls(&mut rng);
    let mut used = Scratch::new();
    for case in 0..1000 {
        let kinds = [case % 7, case / 7 % 7];
        let [a, b] = kinds.map(|k| super::matrix::random_shape(&mut rng, k, &hulls));
        let (at_a, at_b) = super::matrix::random_pair(&mut rng, &a, &b, Vec3::ZERO);
        let fresh = find(&a, &at_a, &b, &at_b, 0.1);
        assert_eq!(fresh, contact(&a, &at_a, &b, &at_b, 0.1, &mut used));
    }
}

/// The bits of a thousand contacts, the same in a debug and a release build and on every target: the
/// inputs come from integers by `+ - * /`, and nothing here calls the platform's maths.
#[test]
fn the_bits_are_the_golden_ones() {
    let mut rng = Rng::stream(13, StreamId(0));
    let r = 0.6;
    let octahedron = Hull::new(
        &[
            vec3(r, 0.0, 0.0),
            vec3(-r, 0.0, 0.0),
            vec3(0.0, 0.9, 0.0),
            vec3(0.0, -0.9, 0.0),
            vec3(0.0, 0.0, r),
            vec3(0.0, 0.0, -r),
        ],
        &[
            [0, 2, 4],
            [4, 2, 1],
            [1, 2, 5],
            [5, 2, 0],
            [4, 3, 0],
            [1, 3, 4],
            [5, 3, 1],
            [0, 3, 5],
        ],
    )
    .unwrap();
    let mut scratch = Scratch::new();
    let mut hash = blake3::Hasher::new();
    let mut found = 0;
    for case in 0..1470 {
        let mut shape = |kind: usize| {
            let mut size = || between(&mut rng, 0.2, 0.8);
            match kind {
                0 => ball(size()),
                1 => capsule(size(), size()),
                2 => boxed(size(), size(), size()),
                3 => cylinder(size(), size()),
                4 => Convex::Triangle([
                    vec3(-size(), 0.0, -size()),
                    vec3(size(), 0.1, -size()),
                    vec3(0.0, -0.1, size()),
                ]),
                _ => Convex::Hull(&octahedron),
            }
        };
        let (a, b) = (shape(case % 6), shape(case / 6 % 6));
        let mut place = || {
            let mut c = || between(&mut rng, -1.0, 1.0);
            Placement {
                position: vec3(c() * 0.8, c() * 0.8, c() * 0.8),
                rotation: Quat {
                    x: c(),
                    y: c(),
                    z: c(),
                    w: c(),
                },
            }
        };
        let (at_a, at_b) = (place(), place());
        let Some(c) = contact(&a, &at_a, &b, &at_b, 0.3, &mut scratch) else {
            continue;
        };
        found += 1;
        let mut put = |v: Vec3| {
            for f in [v.x, v.y, v.z] {
                hash.update(&f.to_bits().to_le_bytes());
            }
        };
        put(c.normal);
        for p in c.points() {
            put(p.on_a);
            put(p.on_b);
            put(vec3(p.gap, 0.0, 0.0));
        }
        hash.update(format!("{:?}", ids(&c)).as_bytes());
    }
    assert!(found > 1000, "{found}");
    assert_eq!(
        &hash.finalize().to_hex()[..32],
        "e8af9311ba6fcf423576f04da624d8c1"
    );
}

/// Input at the edge of sense: never a panic, a NaN or a normal that is not a unit.
#[test]
fn degenerate_shapes_and_places_answer_or_refuse() {
    let mut rng = Rng::stream(14, StreamId(0));
    let zero = Vec3::ZERO;
    let x = vec3(0.4, 0.0, 0.0);
    let wafer = box_hull(vec3(0.5, 1e-4, 0.5));
    let shapes = [
        ball(0.0),
        ball(0.5),
        capsule(0.0, 0.3),
        capsule(0.5, 0.0),
        boxed(1e-6, 1e-6, 1e-6),
        boxed(0.5, 1e-6, 0.5),
        boxed(0.5, 0.5, 0.5),
        cylinder(1e-6, 0.5),
        cylinder(0.5, 1e-6),
        cylinder(0.5, 0.5),
        // A needle and a speck.
        Convex::Triangle([zero, x, vec3(0.2, 1e-6, 0.0)]),
        Convex::Triangle([zero, vec3(1e-6, 0.0, 0.0), vec3(0.0, 1e-6, 0.0)]),
        Convex::Triangle([zero, x, vec3(0.0, 0.0, 0.4)]),
        Convex::Hull(&wafer),
    ];
    let mut scratch = Scratch::new();
    let mut check = |a: &Convex<'_>, pa: Placement, b: &Convex<'_>, pb: Placement| {
        let Some(c) = contact(a, &pa, b, &pb, 0.05, &mut scratch) else {
            return;
        };
        assert!((c.normal.length() - 1.0).abs() < 1e-5, "{a:?} {b:?} {c:?}");
        assert!(!c.points().is_empty(), "{a:?} {pa:?} {b:?} {pb:?}");
        for p in c.points() {
            assert!(p.gap.is_finite() && p.gap <= 0.05);
            assert!(p.on_a.length().is_finite() && p.on_b.length().is_finite());
        }
        let (ra, rb) = (Ref::new(a, &pa, zero), Ref::new(b, &pb, zero));
        let j = judge(&ra, &rb, &c);
        assert!(j.too_wide < 2e-6 && j.off < 1e-5, "{j:?} {a:?} {b:?} {c:?}");
    };
    for a in &shapes {
        for b in &shapes {
            check(a, at(0.0, 0.0, 0.0), b, at(0.0, 0.0, 0.0));
            check(a, at(0.0, 0.0, 0.0), b, at(0.0, 0.5, 0.0));
            check(a, at(0.0, 0.0, 0.0), b, at(0.4, 0.0, 0.4));
            for _ in 0..20 {
                let p = direction(&mut rng) * between(&mut rng, 0.0, 0.8);
                let place = turned(
                    p.x,
                    p.y,
                    p.z,
                    direction(&mut rng),
                    between(&mut rng, 0.0, TAU),
                );
                check(a, at(0.0, 0.0, 0.0), b, place);
            }
        }
    }
    let good = boxed(0.5, 0.5, 0.5);
    let none = |a: Convex<'_>, p: Placement, within: f32| {
        assert_eq!(find(&a, &p, &good, &at(0.0, 0.0, 0.0), within), None);
        assert_eq!(find(&good, &at(0.0, 0.0, 0.0), &a, &p, within), None);
    };
    for bad in [f32::NAN, f32::INFINITY] {
        none(ball(bad), at(0.0, 0.0, 0.0), 0.1);
        none(cylinder(bad, 0.5), at(0.0, 0.0, 0.0), 0.1);
        none(boxed(0.5, bad, 0.5), at(0.0, 0.0, 0.0), 0.1);
        none(
            Convex::Triangle([zero, x, vec3(bad, 0.0, 0.0)]),
            at(0.0, 0.0, 0.0),
            0.1,
        );
        none(good, at(0.0, bad, 0.0), 0.1);
        none(good, at(0.0, 0.0, 0.0), bad);
    }
    none(ball(-0.5), at(0.0, 0.0, 0.0), 0.1);
    none(boxed(0.5, -0.5, 0.5), at(0.0, 0.0, 0.0), 0.1);
    none(boxed(0.5, 0.0, 0.5), at(0.0, 0.0, 0.0), 0.1);
    none(cylinder(0.0, 0.5), at(0.0, 0.0, 0.0), 0.1);
    none(cylinder(0.5, 0.0), at(0.0, 0.0, 0.0), 0.1);
    none(Convex::Triangle([zero, x, x * 2.0]), at(0.0, 0.0, 0.0), 0.1);
    let mut unturned = at(0.0, 0.0, 0.0);
    unturned.rotation.w = 0.0;
    none(good, unturned, 0.1);
}
