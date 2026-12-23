//! Pairs whose answer is known exactly, above all the ones parry gets wrong: level capsules (PHYS-22),
//! a rounded shape's skin over an edge or corner (PHYS-24, PHYS-30, PHYS-31), and a capsule in an
//! upright pillar (PHYS-26).

use super::*;

const BAR: f32 = 1e-6;

fn close(a: Vec3, b: Vec3, bar: f32) -> bool {
    (a - b).length() <= bar
}

/// Checks a contact's gap and normal, both ways round.
#[track_caller]
fn expect(
    a: &Convex<'_>,
    at_a: &Placement,
    b: &Convex<'_>,
    at_b: &Placement,
    normal: Vec3,
    wide: f32,
) -> Contact {
    let c = find(a, at_a, b, at_b, 1.0).unwrap();
    assert!((gap(&c) - wide).abs() <= BAR, "gap {} not {wide}", gap(&c));
    assert!(
        close(c.normal, normal, 1e-5),
        "{:?} not {normal:?}",
        c.normal
    );
    let back = find(b, at_b, a, at_a, 1.0).unwrap();
    assert!((gap(&back) - wide).abs() <= BAR, "back {}", gap(&back));
    assert!(close(back.normal, normal * -1.0, 1e-5), "{:?}", back.normal);
    c
}

const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);
const OUT: Vec3 = Vec3::new(0.0, 0.0, 1.0);

#[test]
fn balls_touch_along_the_line_between_them() {
    let (a, b) = (ball(0.5), ball(0.25));
    for d in [0.1, 0.7, 0.75, 1.0] {
        let there = vec3(0.6, 0.0, 0.8) * d;
        let c = expect(
            &a,
            &at(0.0, 0.0, 0.0),
            &b,
            &at(there.x, there.y, there.z),
            vec3(0.6, 0.0, 0.8),
            d - 0.75,
        );
        assert_eq!(c.points().len(), 1);
    }
    // One centre on the other: any way out is as short, and it is the same one every time.
    let c = find(&a, &at(3.0, 0.0, 0.0), &b, &at(3.0, 0.0, 0.0), 0.0).unwrap();
    assert_eq!((c.normal, gap(&c)), (UP, -0.75));
}

/// PHYS-22: two pawns on flat ground. parry's normal is up to 90° off here.
#[test]
fn level_capsules_part_sideways() {
    let pawn = capsule(0.6, 0.3);
    for d in [1e-4, 0.05, 0.3, 0.5999, 0.6, 0.61, 0.9] {
        for lift in [0.0, 0.2, -0.7] {
            let c = expect(
                &pawn,
                &at(0.0, 0.0, 0.0),
                &pawn,
                &at(d, lift, 0.0),
                X,
                d - 0.6,
            );
            assert_eq!(c.points().len(), 2, "held at both ends");
            let span = c.points()[0].on_a.y - c.points()[1].on_a.y;
            assert!((span.abs() - (1.2 - lift.abs())).abs() < BAR);
        }
    }
    // One standing on the other's head.
    expect(
        &pawn,
        &at(0.0, 0.0, 0.0),
        &pawn,
        &at(0.0, 1.75, 0.0),
        UP,
        -0.05,
    );
    // One in the other: sideways, by both radii.
    let c = find(&pawn, &at(0.0, 0.0, 0.0), &pawn, &at(0.0, 0.0, 0.0), 0.0).unwrap();
    assert_eq!(gap(&c), -0.6);
    assert_eq!(c.normal.y, 0.0);
}

#[test]
fn crossed_capsules_part_square_to_both() {
    let a = capsule(1.0, 0.2);
    let across = |z: f32| turned(0.3, 0.4, z, OUT, TAU / 4.0);
    for z in [0.0f32, 1e-7, 0.01, 0.4, 0.5] {
        let c = expect(
            &a,
            &at(0.0, 0.0, 0.0),
            &capsule(1.0, 0.2),
            &across(z.max(1e-10)),
            OUT,
            z - 0.4,
        );
        assert_eq!(c.points().len(), 1);
    }
    // Nose to tail in one line, a hair apart.
    let thin = capsule(1.0, 0.0);
    let c = find(
        &thin,
        &at(0.0, 0.0, 0.0),
        &thin,
        &at(0.0, 2.0 + 2e-7, 0.0),
        1.0,
    )
    .unwrap();
    assert_eq!(c.normal, UP);
}

/// PHYS-24, PHYS-30 and PHYS-31: a capsule's skin over a box's face, edge and corner, with its core as
/// little as a micrometre away, as a box and as a hull. parry is 5° to 89° off at the edges.
#[test]
fn a_capsules_skin_over_an_edge_or_corner_is_pushed_straight_off_it() {
    let h = vec3(0.5, 1.5, 0.5);
    let hull = box_hull(h);
    let side = 0.5f32.sqrt();
    for shape in [Convex::Box { half_extents: h }, Convex::Hull(&hull)] {
        for core in [1e-6f32, 1e-5, 1e-4, 1e-3, 3e-3, 0.01, 0.1, 0.32] {
            for radius in [0.05f32, 0.33] {
                let pawn = capsule(0.6, radius);
                // Beside the face, and beside the upright edge.
                for (n, start) in [
                    (X, vec3(0.5, 0.2, 0.1)),
                    (vec3(side, 0.0, side), vec3(0.5, 0.2, 0.5)),
                ] {
                    let p = start + n * core;
                    // What the `f32` place really is.
                    let real = if n == X {
                        p.x - 0.5
                    } else {
                        (vec3(p.x, 0.0, p.z) - vec3(0.5, 0.0, 0.5)).length()
                    };
                    let c =
                        find(&shape, &at(0.0, 0.0, 0.0), &pawn, &at(p.x, p.y, p.z), 1.0).unwrap();
                    assert!((gap(&c) - (real - radius)).abs() < BAR);
                    // Under 1e-4 m the placement's own rounding turns the direction.
                    if core >= 1e-4 {
                        assert!(close(c.normal, n, 2e-3), "{core}: {:?} not {n:?}", c.normal);
                    }
                    assert_eq!(c.points().len(), 2);
                }
                // Its lower end over the top corner, lying along the diagonal.
                let n = vec3(1.0, 1.0, 1.0) * (1.0 / 3.0f32.sqrt());
                let end = h + n * core;
                let lean =
                    Quat::from_axis_angle(vec3(side, 0.0, -side), (1.0f32 / 3.0f32.sqrt()).acos());
                let place = Placement {
                    position: end + lean.rotate(UP) * 0.6,
                    rotation: lean,
                };
                let real = (place.position - lean.rotate(UP) * 0.6 - h).length();
                let c = find(&shape, &at(0.0, 0.0, 0.0), &pawn, &place, 1.0).unwrap();
                assert!((gap(&c) - (real - radius)).abs() < 3e-7 + BAR);
                if core >= 1e-3 {
                    assert!(close(c.normal, n, 1e-3), "{core}: {:?}", c.normal);
                }
            }
        }
    }
}

/// PHYS-26: parry's push was wrong wherever the pillar's axis lay inside the capsule.
#[test]
fn a_capsule_in_an_upright_pillar_takes_the_shortest_way_out() {
    let pillar = cylinder(1.0, 0.4);
    let pawn = capsule(0.5, 0.3);
    // (sideways, up): out of the side, out of the top, and over the rim.
    for (x, y, n, wide) in [
        (0.1, 0.0, X, 0.1 - 0.7),
        (0.39, 0.9, X, 0.39 - 0.7),
        (0.05, 1.45, UP, 1.45 - 1.8),
        (0.0, 1.4999, UP, 1.4999 - 1.8),
        (0.7, 0.0, X, 0.0),
        (0.43, 1.54, vec3(0.6, 0.8, 0.0), 0.05 - 0.3),
        (0.7, 1.9, vec3(0.6, 0.8, 0.0), 0.2),
    ] {
        expect(&pillar, &at(0.0, 0.0, 0.0), &pawn, &at(x, y, 0.0), n, wide);
    }
}

#[test]
fn upright_cylinders_part_by_their_sides_ends_or_rims() {
    let (a, b) = (cylinder(1.0, 0.5), cylinder(0.5, 0.25));
    for (x, y, n, wide, held) in [
        (0.7, 0.3, X, -0.05, 2),
        (0.75, 0.0, X, 0.0, 2),
        (0.9, 0.0, X, 0.15, 2),
        (0.2, 1.45, UP, -0.05, 4),
        (0.2, 1.52, UP, 0.02, 4),
        // Rim over rim, 3 to 4.
        (0.78, 1.54, vec3(0.6, 0.8, 0.0), 0.05, 1),
    ] {
        let c = expect(&a, &at(0.0, 0.0, 0.0), &b, &at(x, y, 0.0), n, wide);
        assert_eq!(c.points().len(), held, "at {x}, {y}: {c:?}");
    }
}

#[test]
fn a_cylinder_on_its_side_and_a_ball_on_its_rim() {
    let ground = boxed(5.0, 0.5, 5.0);
    let lying = turned(0.0, 0.749, 0.0, OUT, TAU / 4.0);
    let c = expect(
        &ground,
        &at(0.0, 0.0, 0.0),
        &cylinder(1.0, 0.25),
        &lying,
        UP,
        0.749 - 0.75,
    );
    assert_eq!(c.points().len(), 2);
    expect(
        &cylinder(1.0, 0.5),
        &at(0.0, 0.0, 0.0),
        &ball(0.1),
        &at(0.53, 1.04, 0.0),
        vec3(0.6, 0.8, 0.0),
        0.05 - 0.1,
    );
}

/// The least push of a cylinder leaning over an edge has no flat face to it.
#[test]
fn a_leaning_cylinders_rim_against_the_ground() {
    let ground = boxed(4.0, 1.0, 4.0);
    for angle in [0.01f32, 0.2, 0.8, 1.4] {
        let (sin, cos) = (angle.sin(), angle.cos());
        // The rim's lowest point is this far under the middle.
        let under = 0.7 * cos + 0.3 * sin;
        for wide in [-0.02f32, 0.0, 0.03] {
            let place = turned(0.0, 1.0 + under + wide, 0.0, OUT, angle);
            let c = find(
                &ground,
                &at(0.0, 0.0, 0.0),
                &cylinder(0.7, 0.3),
                &place,
                0.05,
            )
            .unwrap();
            assert!((gap(&c) - wide).abs() < BAR, "{angle} {wide}: {}", gap(&c));
            assert!(close(c.normal, UP, 1e-5));
        }
    }
}

#[test]
fn boxes_part_by_face_edge_and_corner() {
    let cube = boxed(0.5, 0.5, 0.5);
    let c = expect(
        &cube,
        &at(0.0, 0.0, 0.0),
        &cube,
        &at(0.1, 0.98, -0.2),
        UP,
        -0.02,
    );
    assert_eq!(c.points().len(), 4);
    // Two edges crossing: one along Z on top, one along X underneath.
    let diagonal = 0.5 * 2.0f32.sqrt();
    for wide in [-0.05f32, 0.0, 0.05] {
        let c = expect(
            &cube,
            &turned(0.0, 0.0, 0.0, OUT, TAU / 8.0),
            &cube,
            &turned(0.0, 2.0 * diagonal + wide, 0.0, X, TAU / 8.0),
            UP,
            wide,
        );
        assert!(c
            .points()
            .iter()
            .any(|p| (p.gap - wide).abs() < BAR && p.on_a.length() - diagonal < 1e-5));
    }
}

/// A box of any size, near the region's origin or a kilometre out, is as exact (PHYS-24's clip).
#[test]
fn a_small_box_on_five_kilometres_of_ground() {
    let ground = boxed(5000.0, 10.0, 5000.0);
    let crate_ = boxed(0.5, 0.5, 0.5);
    for (x, z) in [(0.0, 0.0), (1000.25, -999.75), (4000.5, 4000.5)] {
        let c = find(
            &ground,
            &at(0.0, -10.0, 0.0),
            &crate_,
            &turned(x, 0.4999, z, UP, 0.3),
            0.02,
        )
        .unwrap();
        assert_eq!(c.points().len(), 4);
        assert_eq!(c.normal, UP);
        for p in c.points() {
            assert!((p.gap - (0.4999 - 0.5)).abs() < 1e-7);
            // As exact in the crate's own frame, however far out.
            assert!((p.on_b.x.abs() - 0.5).abs() < 1e-6 && (p.on_b.z.abs() - 0.5).abs() < 1e-6);
        }
    }
}

#[test]
fn triangles_side_by_side_crossing_and_flat_on_each_other() {
    let t = Convex::Triangle([
        vec3(0.0, 0.0, 0.0),
        vec3(1.0, 0.0, 0.0),
        vec3(0.0, 0.0, 1.0),
    ]);
    // In one plane, apart: no face or edge pair names this direction.
    let c = expect(&t, &at(0.0, 0.0, 0.0), &t, &at(1.25, 0.0, 0.0), X, 0.25);
    assert!(!c.points().is_empty());
    // Flat on each other.
    for lift in [0.0, 0.01] {
        let c = find(&t, &at(0.0, 0.0, 0.0), &t, &at(0.1, lift, 0.1), 0.1).unwrap();
        assert_eq!(c.normal.y.abs(), 1.0);
        assert!((gap(&c) - lift).abs() < BAR);
        assert!(c.points().len() >= 3);
    }
    // Standing on its edge.
    let up = Convex::Triangle([
        vec3(-0.5, 0.0, 0.0),
        vec3(0.5, 0.0, 0.0),
        vec3(0.0, 1.0, 0.0),
    ]);
    let c = expect(
        &boxed(2.0, 0.5, 2.0),
        &at(0.0, 0.0, 0.0),
        &up,
        &at(0.0, 0.49, 0.0),
        UP,
        -0.01,
    );
    assert_eq!(c.points().len(), 2);
}
