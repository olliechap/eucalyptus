//! What last tick's patches change: which of several equal answers is given, and nothing else.

use super::composites::{least_gap, mesh_of, touch};
use super::edges::floor_mesh;
use super::matrix::{count, hulls, random_shape, KINDS};
use super::*;

/// A place a tick later: up to a centimetre and a hundredth of a radian on.
fn a_tick_on(rng: &mut Rng, p: &Placement) -> Placement {
    let way = direction(rng) * between(rng, 0.0, 0.01);
    let turn = Quat::from_axis_angle(direction(rng), between(rng, 0.0, 0.01));
    Placement {
        position: p.position + way,
        rotation: (turn * p.rotation).normalize_or_identity(),
    }
}

/// A warm answer is as far from touching as a cold one, to 1e-6 m, and to 1e-5 m for a cylinder and a
/// round body in it.
#[test]
fn a_warm_answer_is_a_cold_one() {
    let mut rng = Rng::stream(61, StreamId(0));
    let hulls = hulls(&mut rng);
    let mut scratch = Scratch::new();
    let is_round = |k: usize| matches!(KINDS[k], "cylinder" | "capsule");
    let (mut worst, mut round, mut tried) = (0.0f32, 0.0f32, 0);
    for ka in 0..KINDS.len() {
        for kb in 0..KINDS.len() {
            for _ in 0..count(300) {
                let [a, b] = [ka, kb].map(|k| random_shape(&mut rng, k, &hulls));
                let mut at_a = at(0.0, 0.0, 0.0);
                let mut at_b = Placement {
                    position: direction(&mut rng) * between(&mut rng, 0.0, 1.2),
                    rotation: Quat::from_axis_angle(
                        direction(&mut rng),
                        between(&mut rng, 0.0, TAU),
                    ),
                };
                let (a, b) = (Shape::Convex(a), Shape::Convex(b));
                let mut last = touch(&a, &at_a, &b, &at_b, 0.02);
                for _ in 0..4 {
                    (at_a, at_b) = (a_tick_on(&mut rng, &at_a), a_tick_on(&mut rng, &at_b));
                    let cold = touch(&a, &at_a, &b, &at_b, 0.02);
                    last = contacts(&a, &at_a, &b, &at_b, 0.02, &last, &mut scratch).to_vec();
                    assert_eq!(cold.is_empty(), last.is_empty());
                    if cold.is_empty() {
                        continue;
                    }
                    tried += 1;
                    let off = (least_gap(&cold) - least_gap(&last)).abs();
                    let most = if is_round(ka) && is_round(kb) {
                        &mut round
                    } else {
                        &mut worst
                    };
                    *most = most.max(off);
                }
            }
        }
    }
    println!("{tried} warm answers: {worst:.1e} m from the cold ones, {round:.1e} for round pairs");
    assert!(tried > 20_000 && worst <= 1e-6 && round <= 1e-5);
}

/// Round bodies near the axis of a cylinder, where a hundred ways out are almost as short: the warm answer
/// still pushes no further than the cold one, to 1e-5 m.
#[test]
fn a_warm_answer_for_nested_round_bodies_is_a_cold_one() {
    let mut rng = Rng::stream(64, StreamId(0));
    let ring: Vec<Vec3> = (0..64)
        .map(|i| {
            let (turn, y) = ((i / 2) as f32 * TAU / 32.0, (i % 2) as f32 - 0.5);
            vec3(turn.sin() * 0.5, y, turn.cos() * 0.5)
        })
        .collect();
    let drum = hull_of(&ring);
    let inner = [Convex::Hull(&drum), cylinder(0.5, 0.5), capsule(0.5, 0.3)];
    let outer = Shape::Convex(cylinder(1.5, 1.0));
    let here = at(0.0, 0.0, 0.0);
    let mut scratch = Scratch::new();
    let mut worst = 0.0f32;
    for case in 0..count(120) {
        let shape = Shape::Convex(inner[case % 3]);
        let mut place = Placement {
            position: direction(&mut rng) * between(&mut rng, 0.0, 0.02),
            rotation: Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, 0.1)),
        };
        let mut last = Vec::new();
        for _ in 0..10 {
            place = a_tick_on(&mut rng, &place);
            let cold = touch(&outer, &here, &shape, &place, 0.02);
            last = contacts(&outer, &here, &shape, &place, 0.02, &last, &mut scratch).to_vec();
            worst = worst.max((least_gap(&cold) - least_gap(&last)).abs());
        }
    }
    println!("nested round bodies: a warm answer up to {worst:.1e} m from a cold one");
    assert!(worst <= 1e-5);
}

/// A plate that rocks by less than the kernel lets go of keeps the very points that held it, on a floor of
/// one box and on one of triangles, where a cold start may choose others.
#[test]
fn a_rocking_plate_is_held_by_the_same_points() {
    let mut rng = Rng::stream(62, StreamId(0));
    // Eight corners down, all as far out as each other.
    let ring = |y: f32| (0..8).map(move |i| (i as f32 * TAU / 8.0, y));
    let corners: Vec<Vec3> = ring(-0.1)
        .chain(ring(0.1))
        .map(|(turn, y)| vec3(turn.sin(), y, turn.cos()))
        .collect();
    let plate = hull_of(&corners);
    let mesh = floor_mesh(&mut rng, |_, _| 0.0);
    let floors = [
        (Shape::Convex(boxed(5.0, 1.0, 5.0)), -1.0),
        (Shape::Mesh(&mesh), 0.0),
    ];
    let mut scratch = Scratch::new();
    for (floor, y) in floors {
        let above = Shape::Convex(Convex::Hull(&plate));
        let mut last: Vec<Patch> = Vec::new();
        let (mut cold_changes, mut before) = (0, Vec::new());
        for tick in 0..200 {
            let rock = Quat::from_axis_angle(direction(&mut rng), 1e-7);
            let place = Placement {
                position: vec3(0.013, 0.1 - 1e-5, 0.021),
                rotation: rock,
            };
            let names = |patches: &[Patch]| -> Vec<_> {
                let points = patches.iter().flat_map(|p| p.points());
                points.map(|p| (p.parts, p.point.feature)).collect()
            };
            let cold = names(&touch(&floor, &at(0.0, y, 0.0), &above, &place, 0.02));
            let warm = contacts(
                &floor,
                &at(0.0, y, 0.0),
                &above,
                &place,
                0.02,
                &last,
                &mut scratch,
            );
            if tick > 0 {
                assert_eq!(names(&last), names(warm), "tick {tick}");
                cold_changes += usize::from(before != cold);
            }
            last = warm.to_vec();
            before = cold;
        }
        println!("a cold start changed its points in {cold_changes} of 199 ticks");
    }
}

fn square(turned_over: bool) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    let vertices = corners.map(|(x, z)| vec3(x, 0.0, z)).to_vec();
    let up = [[0, 2, 1], [0, 3, 2]];
    let down = up.map(|[a, b, c]| [a, c, b]);
    (vertices, if turned_over { down } else { up }.to_vec())
}

/// A mesh from content is solid where it is closed and wound outwards, and holds from both sides where it
/// is not.
#[test]
fn a_sheet_holds_from_both_sides_and_a_solid_from_outside() {
    let ball = Shape::Convex(ball(0.1));
    let here = at(0.0, 0.0, 0.0);
    for over in [false, true] {
        let (vertices, mut triangles) = square(over);
        for both in [false, true] {
            if both {
                // Content that has both windings already gets no third.
                triangles.extend(square(!over).1);
            }
            let sheet = Mesh::from_content(&vertices, &triangles).unwrap();
            let sheet = Shape::Mesh(&sheet);
            // Over the middle, over the diagonal, near the border, and sunk in by less than the radius.
            for (x, z) in [(0.3, -0.2), (0.2, 0.2), (0.99, 0.1)] {
                for side in [1.0, -1.0] {
                    for depth in [0.01, 0.09] {
                        let place = at(x, side * (0.1 - depth), z);
                        let got = touch(&sheet, &here, &ball, &place, 0.02);
                        assert_eq!(got.len(), 1, "{over} {both} {x} {side} {depth}: {got:?}");
                        assert!((got[0].normal.y - side).abs() < 1e-6, "{got:?}");
                        assert!((least_gap(&got) + depth).abs() < 1e-6, "{got:?}");
                        assert_eq!(got[0].points().len(), 1);
                    }
                }
            }
            // Beside the border it is pushed off it, sideways.
            let got = touch(&sheet, &here, &ball, &at(1.05, 0.001, 0.0), 0.02);
            assert!(got.iter().any(|p| p.normal.x > 0.99), "{got:?}");
        }
    }
    let block = mesh_of(&box_hull(vec3(1.0, 1.0, 1.0)));
    let (corners, triangles) = box_mesh(vec3(1.0, 1.0, 1.0));
    let given: Vec<[u32; 3]> = triangles.iter().map(|t| t.map(u32::from)).collect();
    let inside_out: Vec<[u32; 3]> = given.iter().map(|[a, b, c]| [*a, *c, *b]).collect();
    let solid = Mesh::from_content(&corners, &given).unwrap();
    let hollow = Mesh::from_content(&corners, &inside_out).unwrap();
    let inside = at(0.0, 0.93, 0.0);
    let from_inside = |m: &Mesh| touch(&Shape::Mesh(m), &here, &ball, &inside, 0.02);
    // The solid pushes nothing whose middle is past its face; the one wound inside out keeps it in.
    assert!(from_inside(&solid).is_empty() && from_inside(&block).is_empty());
    let kept_in = from_inside(&hollow);
    assert!(
        kept_in.len() == 1 && kept_in[0].normal.y < -0.999,
        "{kept_in:?}"
    );
    let outside = at(0.0, 1.07, 0.0);
    for m in [&solid, &hollow] {
        let got = touch(&Shape::Mesh(m), &here, &ball, &outside, 0.02);
        assert!(got.len() == 1 && got[0].normal.y > 0.999, "{got:?}");
    }
    // Two pieces in one mesh are each what they are by themselves.
    let far = |p: &Vec3| *p + vec3(10.0, 0.0, 0.0);
    let mut vertices = corners.clone();
    vertices.extend(square(false).0.iter().map(far));
    let mut both = given.clone();
    both.extend(square(false).1.iter().map(|t| t.map(|i| i + 8)));
    let mesh = Mesh::from_content(&vertices, &both).unwrap();
    assert!(from_inside(&mesh).is_empty());
    let under = touch(
        &Shape::Mesh(&mesh),
        &here,
        &ball,
        &at(10.2, -0.05, 0.1),
        0.02,
    );
    assert!(under.len() == 1 && under[0].normal.y < -0.999, "{under:?}");
}

/// A box slides and rolls over a sheet from either side with no push but straight off it: its inner edges
/// are as smooth as a solid floor's.
#[test]
fn a_sheet_has_no_ghost_edges() {
    let mut rng = Rng::stream(63, StreamId(0));
    let n = 9u32;
    let vertices: Vec<Vec3> = (0..n * n)
        .map(|i| vec3((i % n) as f32 - 4.0, 0.0, (i / n) as f32 - 4.0))
        .collect();
    let mut triangles = Vec::new();
    for i in (0..n * (n - 1)).filter(|i| i % n != n - 1) {
        triangles.extend([[i, i + n, i + 1], [i + 1, i + n, i + n + 1]]);
    }
    let sheet = Mesh::from_content(&vertices, &triangles).unwrap();
    for case in 0..count(2_000) {
        let side = if case % 2 == 0 { 1.0 } else { -1.0 };
        let depth = between(&mut rng, -0.01, 0.05);
        let half = vec3(0.4, 0.3, 0.6);
        let place = Placement {
            position: vec3(
                between(&mut rng, -3.0, 3.0),
                side * (half.y - depth),
                between(&mut rng, -3.0, 3.0),
            ),
            rotation: Quat::from_axis_angle(vec3(0.0, 1.0, 0.0), between(&mut rng, 0.0, TAU)),
        };
        let below = Shape::Mesh(&sheet);
        let above = Shape::Convex(boxed(half.x, half.y, half.z));
        let got = touch(&below, &at(0.0, 0.0, 0.0), &above, &place, 0.02);
        assert_eq!(got.len(), 1, "{case} {depth}: {got:?}");
        assert!((got[0].normal.y - side).abs() < 1e-6, "{case}: {got:?}");
        assert!((least_gap(&got) + depth).abs() < 1e-5, "{case}: {got:?}");
        assert_eq!(got[0].points().len(), 4);
    }
}
