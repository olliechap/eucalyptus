//! Edges inside a surface or a compound: nothing that slides over them may feel them, and what stands
//! out must still be felt.

use std::sync::Arc;

use super::composites::{least_gap, mesh_of, touch};
use super::matrix::{count, hulls, random_shape, KINDS};
use super::*;

/// The floors' half width, half thickness and cells a side.
const HALF: f32 = 4.0;
const THICK: f32 = 0.5;
const CELLS: u32 = 8;

fn flat_field() -> Field {
    let side = CELLS + 1;
    let heights = vec![0.0; (side * side) as usize];
    let size = vec3(2.0 * HALF, 1.0, 2.0 * HALF);
    Field::new(side, side, heights, size, None).unwrap()
}

/// A flat square cut up unevenly, each cell across either way, with `height` at each inner corner.
pub(super) fn floor_mesh(rng: &mut Rng, height: impl Fn(f32, f32) -> f32) -> Mesh {
    let side = CELLS + 1;
    let cell = 2.0 * HALF / CELLS as f32;
    let mut vertices = Vec::new();
    for r in 0..side {
        for c in 0..side {
            let inner = |i: u32| i > 0 && i < CELLS;
            let mut at = |i: u32, free: bool| {
                let off = if free { between(rng, -0.4, 0.4) } else { 0.0 };
                (i as f32 + off) * cell - HALF
            };
            let (x, z) = (at(c, inner(c)), at(r, inner(r)));
            vertices.push(vec3(x, height(x, z), z));
        }
    }
    let mut triangles = Vec::new();
    for r in 0..CELLS {
        for c in 0..CELLS {
            let i = r * side + c;
            let [p, q, s, t] = [i, i + side, i + side + 1, i + 1];
            if rng.f32() < 0.5 {
                triangles.extend([[p, q, t], [q, s, t]]);
            } else {
                triangles.extend([[p, q, s], [p, s, t]]);
            }
        }
    }
    Mesh::new(&vertices, &triangles).unwrap()
}

/// Flush tiles, every other one a hull.
fn tiles() -> Compound {
    let half = HALF / CELLS as f32;
    let hull = Arc::new(box_hull(vec3(half, THICK, half)));
    let pieces = (0..CELLS * CELLS)
        .map(|i| {
            let centre = |i: u32| (2 * i + 1) as f32 * half - HALF;
            let place = at(centre(i % CELLS), -THICK, centre(i / CELLS));
            let half_extents = vec3(half, THICK, half);
            let piece = match (i % CELLS + i / CELLS) % 2 {
                0 => Piece::Hull(hull.clone()),
                _ => Piece::Box { half_extents },
            };
            (place, piece)
        })
        .collect();
    Compound::new(pieces).unwrap()
}

/// `inner`, given in the frame of `outer`.
pub(super) fn within(outer: &Placement, inner: &Placement) -> Placement {
    Placement {
        position: outer.position + outer.rotation.rotate(inner.position),
        rotation: outer.rotation * inner.rotation,
    }
}

/// How far `shape`, turned so, reaches below its own origin.
pub(super) fn depth_below(shape: &Convex<'_>, rotation: Quat) -> f32 {
    let place = Placement {
        position: Vec3::ZERO,
        rotation,
    };
    let r = super::reference::Ref::new(shape, &place, Vec3::ZERO);
    let origin = ball(0.0);
    let o = super::reference::Ref::new(&origin, &at(0.0, 0.0, 0.0), Vec3::ZERO);
    super::reference::push(&o, &r, super::super::vec::V::Y) as f32
}

/// Patches in few words, with their normals turned by `turn`.
fn told(got: &[Patch], turn: impl Fn(Vec3) -> Vec3) -> String {
    let mut out = String::new();
    for p in got {
        let parts: Vec<_> = p.points().iter().map(|q| (q.parts, q.point.gap)).collect();
        out += &format!("\n  {:?} {parts:?}", turn(p.normal));
    }
    out
}

/// A floor in pieces is a floor: the same way up, the same gap and as much held up as by one slab,
/// wherever a shape is on it, however it lies and as deep as a tick's fall, with the floor lying any
/// way round.
#[test]
fn a_floor_in_pieces_is_as_smooth_as_a_slab() {
    let mut rng = Rng::stream(41, StreamId(0));
    let hulls = hulls(&mut rng);
    let (field, mesh, tiles) = (flat_field(), floor_mesh(&mut rng, |_, _| 0.0), tiles());
    let floors = [
        ("field", Shape::Field(&field)),
        ("mesh", Shape::Mesh(&mesh)),
        ("tiles", Shape::Compound(&tiles)),
    ];
    let slab = boxed(HALF, THICK, HALF);
    let mut failures = Vec::new();
    for (name, floor) in &floors {
        for (kind, mover) in KINDS.iter().enumerate() {
            if *mover == "triangle" {
                continue;
            }
            let (mut tilt, mut off, mut bad) = (0.0f32, 0.0f32, 0);
            for case in 0..count(150) {
                let shape = random_shape(&mut rng, kind, &hulls);
                let spin = Quat::from_axis_angle(vec3(0.0, 1.0, 0.0), between(&mut rng, 0.0, TAU));
                let turn = match case % 3 {
                    0 => spin,
                    1 => {
                        let lean = between(&mut rng, 0.0, 0.01);
                        Quat::from_axis_angle(direction(&mut rng), lean) * spin
                    }
                    _ => Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, TAU)),
                };
                let sunk = between(&mut rng, -0.02, 0.015);
                let mut place =
                    |x: f32| (x * 64.0).round() / 64.0 + between(&mut rng, -0.003, 0.003);
                // As often as not a few millimetres either side of a line between cells.
                let (x, z) = (place(1.3 * (case % 5) as f32 / 4.0), place(-0.7));
                let on = Placement {
                    position: vec3(x, depth_below(&shape, turn) + sunk, z),
                    rotation: turn,
                };
                let world = Placement {
                    position: vec3(8.0, -4.0, 3.0) * (case % 2) as f32,
                    rotation: Quat::from_axis_angle(
                        direction(&mut rng),
                        between(&mut rng, 0.0, TAU),
                    ),
                };
                let there = within(&world, &on);
                let up = world.rotation.rotate(vec3(0.0, 1.0, 0.0));
                let under = within(&world, &at(0.0, -THICK, 0.0));
                let whole = find(&slab, &under, &shape, &there, 0.02);
                let got = touch(floor, &world, &Shape::Convex(shape), &there, 0.02);
                let Some(whole) = whole else {
                    bad += usize::from(!got.is_empty());
                    continue;
                };
                let lean = got
                    .iter()
                    .map(|p| (p.normal - up).length())
                    .fold(0.0, f32::max);
                let gap_off = (least_gap(&got) - gap(&whole)).abs();
                (tilt, off) = (tilt.max(lean), off.max(gap_off));
                let one = got.len() == 1 && got[0].points().len() >= whole.points().len().min(4);
                if !(one && lean < 1e-3 && gap_off < 1e-4) {
                    bad += 1;
                    if failures.len() < 40 {
                        let up_in = |n: Vec3| world.rotation.inverse().rotate(n);
                        failures.push(format!(
                            "{name} {mover} #{case} {on:?}: gap {}, {} points, sunk {sunk}{}",
                            gap(&whole),
                            whole.points().len(),
                            told(&got, up_in),
                        ));
                    }
                }
            }
            println!("{name} {mover}: tilt {tilt:.1e}, gap off {off:.1e}, {bad} bad");
        }
    }
    for f in &failures {
        println!("{}", &f[..f.len().min(2500)]);
    }
    assert!(failures.is_empty());
}

pub(super) const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);

fn normals(patches: &[Patch]) -> Vec<(Vec3, f32)> {
    patches
        .iter()
        .map(|p| (p.normal, least_gap(&[*p])))
        .collect()
}

/// That `patches` push `ways`, each `(normal, gap)`, and no other way.
fn assert_ways(patches: &[Patch], ways: &[(Vec3, f32)]) {
    assert_these(&normals(patches), ways);
}

/// The same of contacts given as `(normal, gap)`.
pub(super) fn assert_these(got: &[(Vec3, f32)], ways: &[(Vec3, f32)]) {
    for (n, gap) in ways {
        let there = |(m, g): &(Vec3, f32)| (*m - *n).length() < 1e-4 && (g - gap).abs() < 1e-5;
        assert!(got.iter().any(there), "{n:?} by {gap} is not in {got:?}");
    }
    for (m, _) in got {
        let asked = ways.iter().any(|(n, _)| (*m - *n).length() < 1e-4);
        assert!(asked, "{got:?} for {ways:?}");
    }
}

/// A floor, a riser `rise` high at x = 0 and a floor on top, in strips a quarter of a metre wide.
fn step_mesh(rise: f32) -> Mesh {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for i in 0..=16u32 {
        let z = i as f32 * 0.25 - 2.0;
        for (x, y) in [
            (-2.0, 0.0),
            (-0.3, 0.0),
            (0.0, 0.0),
            (0.0, rise),
            (0.2, rise),
            (2.0, rise),
        ] {
            vertices.push(vec3(x, y, z));
        }
        if i > 0 {
            for j in 0..5 {
                let (p, q) = (6 * (i - 1) + j, 6 * i + j);
                triangles.extend([[p, q, p + 1], [q, q + 1, p + 1]]);
            }
        }
    }
    Mesh::new(&vertices, &triangles).unwrap()
}

/// Inner edges are quiet, but a step still stops what runs into it, by its riser and not by lifting it
/// over, and the floor still holds it.
#[test]
fn a_step_is_felt_by_its_riser() {
    let mesh = step_mesh(0.3);
    let step = Shape::Mesh(&mesh);
    let here = at(0.0, 0.0, 0.0);
    let left = vec3(-1.0, 0.0, 0.0);
    for i in 0..40 {
        let z = i as f32 * 0.013;
        let place = at(-0.49, 0.498, z);
        let cube = Shape::Convex(boxed(0.5, 0.5, 0.5));
        assert_ways(
            &touch(&step, &here, &cube, &place, 0.02),
            &[(UP, -0.002), (left, -0.01)],
        );
        // Up on the step, over its rim.
        let place = at(0.3, 0.798, z);
        assert_ways(&touch(&step, &here, &cube, &place, 0.02), &[(UP, -0.002)]);
        let upright = Shape::Convex(capsule(0.5, 0.3));
        let place = at(-0.29, 0.798, z);
        assert_ways(
            &touch(&step, &here, &upright, &place, 0.005),
            &[(UP, -0.002), (left, -0.01)],
        );
    }
}

/// The floor and wall of a compound too, and a tile that stands proud of the next by more than a hair.
#[test]
fn a_wall_and_a_lip_of_a_compound_are_felt() {
    let slab = |x: f32, y: f32, z: f32| Piece::Box {
        half_extents: vec3(x, y, z),
    };
    let left = vec3(-1.0, 0.0, 0.0);
    let here = at(0.0, 0.0, 0.0);
    let cube = Shape::Convex(boxed(0.5, 0.5, 0.5));
    let room = Compound::new(vec![
        (at(-1.0, -0.5, 0.0), slab(1.0, 0.5, 2.0)),
        (at(0.5, 0.5, 0.0), slab(0.5, 1.5, 2.0)),
        (at(-3.0, -0.5, 0.0), slab(1.0, 0.5, 2.0)),
    ])
    .unwrap();
    let got = touch(
        &Shape::Compound(&room),
        &here,
        &cube,
        &at(-0.49, 0.498, 0.1),
        0.02,
    );
    assert_ways(&got, &[(UP, -0.002), (left, -0.01)]);
    let lip = Compound::new(vec![
        (at(-1.0, -0.5, 0.0), slab(1.0, 0.5, 2.0)),
        (at(1.0, -0.495, 0.0), slab(1.0, 0.5, 2.0)),
    ])
    .unwrap();
    let got = touch(
        &Shape::Compound(&lip),
        &here,
        &cube,
        &at(-0.499, 0.498, 0.1),
        0.02,
    );
    assert_ways(&got, &[(UP, -0.002), (left, -0.001)]);
}

/// A hollow has no edge along its bottom: a ball in it rests on its two sides.
#[test]
fn the_bottom_of_a_valley_is_two_slopes() {
    let slope = |x: f32| x.abs() * 0.5;
    let mut rng = Rng::stream(42, StreamId(0));
    // Corners on the line x = 0 stay on it.
    let mesh = {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for i in 0..=8u32 {
            for x in [-2.0, -0.7, 0.0, 0.9, 2.0] {
                let z = i as f32 * 0.5 - 2.0 + between(&mut rng, -0.1, 0.1);
                vertices.push(vec3(x, slope(x), z));
            }
        }
        for i in 0..8u32 {
            for j in 0..4 {
                let (p, q) = (5 * i + j, 5 * i + 5 + j);
                triangles.extend([[p, q, p + 1], [q, q + 1, p + 1]]);
            }
        }
        Mesh::new(&vertices, &triangles).unwrap()
    };
    let len = 1.25f32.sqrt();
    let sides = [
        vec3(0.5 / len, 1.0 / len, 0.0),
        vec3(-0.5 / len, 1.0 / len, 0.0),
    ];
    let r = 0.3;
    for i in 0..100 {
        let place = at(0.0, r * len - 0.001 * len, i as f32 * 0.02 - 1.0);
        let got = touch(
            &Shape::Mesh(&mesh),
            &at(0.0, 0.0, 0.0),
            &Shape::Convex(ball(r)),
            &place,
            0.02,
        );
        assert_ways(&got, &[(sides[0], -0.001), (sides[1], -0.001)]);
    }
}

/// What is behind a surface is not touched by it, nor is what sinks past its middle; its open rim and
/// the rim of a hole are touched from beside.
#[test]
fn surfaces_push_out_of_their_fronts_only() {
    let square = [
        vec3(-1.0, 0.0, -1.0),
        vec3(-1.0, 0.0, 1.0),
        vec3(1.0, 0.0, 1.0),
        vec3(1.0, 0.0, -1.0),
    ];
    let sheet = Mesh::new(&square, &[[0, 1, 2], [0, 2, 3]]).unwrap();
    let back = Mesh::new(&square, &[[0, 2, 1], [0, 3, 2]]).unwrap();
    // Cells of a metre, with the middle four out.
    let holes = [21, 22, 27, 28].iter().fold(0u32, |w, i| w | 1 << (i - 7));
    let field = Field::new(
        7,
        7,
        vec![0.0; 49],
        vec3(6.0, 1.0, 6.0),
        Some(vec![holes, 0]),
    )
    .unwrap();
    let here = at(0.0, 0.0, 0.0);
    let cube = Shape::Convex(boxed(0.2, 0.2, 0.2));
    let on = |s: &Shape<'_>, p: Placement| touch(s, &here, &cube, &p, 0.02);
    let (sheet, back, field) = (
        Shape::Mesh(&sheet),
        Shape::Mesh(&back),
        Shape::Field(&field),
    );
    assert_ways(&on(&sheet, at(0.0, 0.19, 0.0)), &[(UP, -0.01)]);
    assert_ways(&on(&sheet, at(0.0, 0.01, 0.0)), &[(UP, -0.19)]);
    assert!(on(&sheet, at(0.0, -0.01, 0.0)).is_empty());
    assert!(on(&sheet, at(0.0, -0.19, 0.0)).is_empty());
    assert!(on(&back, at(0.0, 0.19, 0.0)).is_empty());
    assert_ways(
        &on(&back, at(0.0, -0.19, 0.0)),
        &[(vec3(0.0, -1.0, 0.0), -0.01)],
    );
    assert_ways(
        &on(&sheet, at(1.19, 0.05, 0.3)),
        &[(vec3(1.0, 0.0, 0.0), -0.01)],
    );
    assert_ways(&on(&field, at(2.0, 0.19, 0.0)), &[(UP, -0.01)]);
    let falls = (0..6).flat_map(|r| (0..6).map(move |c| (r, c)));
    let open: Vec<_> = falls
        .filter(|(r, c)| on(&field, at(*c as f32 - 2.5, 0.19, *r as f32 - 2.5)).is_empty())
        .collect();
    assert_eq!(open.len(), 4, "{open:?}");
    // Both ways up at once, as a double-sided card is authored: the side it is on pushes it.
    let card = Mesh::new(&square, &[[0, 1, 2], [0, 2, 3], [0, 2, 1], [0, 3, 2]]).unwrap();
    assert_ways(&on(&Shape::Mesh(&card), at(0.0, 0.19, 0.0)), &[(UP, -0.01)]);
    assert_ways(
        &on(&Shape::Mesh(&card), at(0.0, -0.19, 0.0)),
        &[(vec3(0.0, -1.0, 0.0), -0.01)],
    );
}

/// Two height field tiles side by side: nothing is felt where they meet level, and where they meet at a
/// ridge or a hollow what crosses is held as well as by one field.
#[test]
fn a_ball_crosses_from_tile_to_tile() {
    let tile = |height: &dyn Fn(f32) -> f32, from: f32| {
        let heights = (0..25).map(|i| height(from + (i % 5) as f32));
        Field::new(5, 5, heights.collect(), vec3(4.0, 1.0, 4.0), None).unwrap()
    };
    let r = 0.4;
    for slope in [0.0f32, -0.3, 0.3] {
        let height = |x: f32| slope * x.abs();
        let tiles = [tile(&height, -4.0), tile(&height, 0.0)];
        for i in 0..400 {
            let x = i as f32 * 0.005 - 1.0;
            let len = (1.0 + slope * slope).sqrt();
            // 2 mm into the slope it is over, or the ridge.
            let y = if slope < 0.0 && x.abs() < -slope / len * r {
                ((r - 0.002) * (r - 0.002) - x * x).sqrt()
            } else {
                height(x) + (r - 0.002) * len
            };
            let shape = Shape::Convex(ball(r));
            let place = at(x, y, 0.3);
            let got: Vec<Patch> = tiles
                .iter()
                .zip([-2.0, 2.0])
                .flat_map(|(t, at_x)| {
                    touch(&Shape::Field(t), &at(at_x, 0.0, 0.0), &shape, &place, 0.02)
                })
                .collect();
            // Off the ridge each tile holds it along its own way, no more than this short.
            let short = r * (1.0 - 1.0 / len);
            let held = least_gap(&got);
            assert!(
                held > -0.0021 && held < -0.0019 + short,
                "{slope} at {x}: {held}"
            );
            for (n, _) in normals(&got) {
                assert!(n.y > 0.99 / len, "{slope} at {x}: {n:?}");
                assert!(slope != 0.0 || (n - UP).length() < 1e-5, "{x}: {n:?}");
            }
        }
    }
}

/// Boxes and cylinders over the line between two tiles are held as by one field, to within what the
/// tiles cannot know of each other: how the ground goes on past their borders.
#[test]
fn a_box_over_two_tiles_is_held_as_by_one_field() {
    let mut rng = Rng::stream(44, StreamId(0));
    let spin = |rng: &mut Rng| Quat::from_axis_angle(direction(rng), between(rng, 0.0, TAU));
    for slope in [0.0f32, -0.3, 0.3] {
        let make = |from: f32, side: u32| {
            let height = |i: u32| slope * (from + (i % side) as f32).abs();
            let heights = (0..side * 5).map(height).collect();
            let size = vec3((side - 1) as f32, 1.0, 4.0);
            Field::new(5, side, heights, size, None).unwrap()
        };
        let (left, right, whole) = (make(-4.0, 5), make(0.0, 5), make(-4.0, 9));
        for shape in [boxed(0.3, 0.2, 0.3), capsule(0.3, 0.2), ball(0.3)] {
            let (mut over, mut under, mut lean) = (0.0f32, 0.0f32, 0.0f32);
            for _ in 0..count(300) {
                let turn = spin(&mut rng);
                let mut place = Placement {
                    position: vec3(between(&mut rng, -0.4, 0.4), 1.0, 0.3),
                    rotation: turn,
                };
                let on = |f: &Field, x: f32, p: &Placement| {
                    touch(
                        &Shape::Field(f),
                        &at(x, 0.0, 0.0),
                        &Shape::Convex(shape),
                        p,
                        0.02,
                    )
                };
                // Down to where the ground first meets it, by its lowest corner, then a few millimetres.
                let clear = |y: f32| {
                    let p = Placement {
                        position: vec3(place.position.x, y, 0.3),
                        ..place
                    };
                    on(&whole, 0.0, &p).iter().all(|p| least_gap(&[*p]) > 0.0)
                };
                let mut high = 1.0f32;
                while clear(high - 0.002) {
                    high -= 0.002;
                }
                place.position.y = high - between(&mut rng, 0.0, 0.007);
                let one = on(&whole, 0.0, &place);
                let mut two = on(&left, -2.0, &place);
                two.extend(on(&right, 2.0, &place));
                over = over.max(least_gap(&one) - least_gap(&two));
                under = under.max(least_gap(&two) - least_gap(&one));
                let most = |g: &[Patch]| g.iter().map(|p| 1.0 - p.normal.y).fold(0.0, f32::max);
                lean = lean.max(most(&two) - most(&one));
            }
            println!("{slope} {shape:?}: over {over:.1e}, under {under:.1e}, lean {lean:.1e}");
            assert!(over < 0.002 && under < 1e-6 && lean < 0.05);
            assert!(slope < 0.0 || over.max(lean) < 1e-6);
        }
    }
}

/// What has sunk into the ground is pushed most of the way back up or farther, as deep as half its
/// thickness, over level ground, a ridge and a hollow.
#[test]
fn what_sinks_into_the_ground_is_pushed_up() {
    let mut rng = Rng::stream(45, StreamId(0));
    for slope in [0.0f32, -0.3, 0.3] {
        let heights = (0..45)
            .map(|i| slope * ((i % 9) as f32 - 4.0).abs())
            .collect();
        let whole = Field::new(5, 9, heights, vec3(8.0, 1.0, 4.0), None).unwrap();
        for shape in [boxed(0.3, 0.2, 0.3), capsule(0.3, 0.2), ball(0.3)] {
            for _ in 0..count(300) {
                let turn = Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, TAU));
                let x = between(&mut rng, -0.4, 0.4);
                let on = |y: f32| {
                    let p = Placement {
                        position: vec3(x, y, 0.3),
                        rotation: turn,
                    };
                    least_gap(&touch(
                        &Shape::Field(&whole),
                        &at(0.0, 0.0, 0.0),
                        &Shape::Convex(shape),
                        &p,
                        0.02,
                    ))
                };
                let mut high = 1.0f32;
                while on(high) > 0.0 {
                    high -= 0.002;
                }
                for step in 1..=8 {
                    let deep = 0.02 * step as f32;
                    let gap = on(high - deep);
                    assert!(
                        gap < -0.4 * deep,
                        "{slope} {shape:?} {turn:?} {x}: {gap} at {deep}"
                    );
                }
            }
        }
    }
}

/// Whatever has sunk into a closed mesh with its middle still outside has a contact that pushes it out,
/// however deep it is, and pushed so it comes all the way out. One in 10,000 may have none: of 117,709
/// random ones 9 had, 0.2 m deep or more, where the one triangle with the middle in front is clear of the
/// body and only the others are in it (accepted by the Decision Maker; PHYS-11 closes or bounds it).
#[test]
fn a_closed_mesh_pushes_out_what_has_its_middle_outside() {
    let mut rng = Rng::stream(46, StreamId(0));
    let hulls = hulls(&mut rng);
    let meshes: Vec<Mesh> = hulls.iter().map(mesh_of).collect();
    let (mut sunk, mut missed, mut stuck) = (0, 0, 0);
    let mut worst = 0;
    for (kind, name) in KINDS.iter().enumerate() {
        if *name == "triangle" {
            continue;
        }
        for case in 0..count(400) {
            let i = case % hulls.len();
            let solid = Convex::Hull(&hulls[i]);
            let mesh = Shape::Mesh(&meshes[i]);
            let b = random_shape(&mut rng, kind, &hulls);
            let here = Placement {
                position: Vec3::ZERO,
                rotation: Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, TAU)),
            };
            let rotation = Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, TAU));
            // From just outside the mesh inwards to its middle.
            let way = direction(&mut rng);
            let middle = match b {
                Convex::Hull(h) => rotation.rotate(h.centre.f32()),
                _ => Vec3::ZERO,
            };
            let depth_of = |p: Vec3| {
                let dot = ball(1e-4);
                let at_p = at(p.x, p.y, p.z);
                find(&solid, &here, &dot, &at_p, 100.0).map_or(9.0, |c| gap(&c))
            };
            let mut out = 0.0;
            while depth_of(way * out) < 0.0 {
                out += 0.01;
            }
            let mut place = Placement {
                position: way * (out + between(&mut rng, 0.0, 0.3)) - middle,
                rotation,
            };
            if find(&solid, &here, &b, &place, 0.0).is_none_or(|c| gap(&c) > -1e-3) {
                continue;
            }
            sunk += 1;
            let mut pushes = 0;
            while find(&solid, &here, &b, &place, 0.0).is_some_and(|c| gap(&c) < -1e-3) {
                let got = touch(&mesh, &here, &Shape::Convex(b), &place, 0.02);
                let deepest = got
                    .iter()
                    .min_by(|p, q| least_gap(&[**p]).total_cmp(&least_gap(&[**q])));
                let Some(p) = deepest.filter(|p| least_gap(&[**p]) < 0.0) else {
                    missed += 1;
                    if missed < 4 {
                        println!("{name} on hull {i}, after {pushes}: {got:?}");
                    }
                    break;
                };
                place.position += p.normal * (1e-4 - least_gap(&[*p]));
                pushes += 1;
                if pushes == 40 {
                    stuck += 1;
                    break;
                }
            }
            worst = worst.max(pushes);
        }
    }
    println!("{sunk} sunk in, {missed} with nothing to push them, {stuck} not out; {worst} pushes at most");
    assert!(sunk > 1000 && stuck == 0);
    assert!(missed * 10_000 <= sunk, "{missed} of {sunk}");
}

type Name = ([u32; 2], [FeatureId; 2]);

fn names(patches: &[Patch]) -> Vec<Name> {
    let points = patches.iter().flat_map(|p| p.points());
    points.map(|p| (p.parts, p.point.feature)).collect()
}

/// What rests and rocks by a tenth of a millimetre keeps the names of its points on a floor of any make,
/// and over a table's rim by a hundredth, and no two points have one name.
#[test]
fn names_last_while_the_same_parts_touch() {
    let mut rng = Rng::stream(43, StreamId(0));
    let hull = box_hull(vec3(0.5, 0.5, 0.5));
    let (field, tiles) = (flat_field(), tiles());
    let mesh = floor_mesh(&mut rng, |_, _| 0.0);
    let table = mesh_of(&box_hull(vec3(0.6, 0.5, 0.6)));
    let floors = [
        ("field", Shape::Field(&field), 0.0),
        ("mesh", Shape::Mesh(&mesh), 0.0),
        ("tiles", Shape::Compound(&tiles), 0.0),
        ("table", Shape::Mesh(&table), 0.5),
    ];
    let cube = boxed(0.5, 0.5, 0.5);
    for (name, floor, top) in &floors {
        // What two outlines share may have more than four corners, and then the deepest is one of the
        // four, which is not the same one each time once they differ by more than a hundredth of a
        // millimetre.
        let rock = if *name == "table" { 1e-5 } else { 1e-4 };
        for shape in [cube, Convex::Hull(&hull)] {
            for spot in 0..6 {
                let mut first = None;
                let (x, z) = (between(&mut rng, -0.4, 0.4), between(&mut rng, -0.4, 0.4));
                let spin = Quat::from_axis_angle(UP, 0.37 * spot as f32 + 0.1);
                for tick in 0..100 {
                    let turn =
                        Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, rock));
                    let place = Placement {
                        position: vec3(x, top + 0.5 + between(&mut rng, -1e-4, 0.0), z),
                        rotation: turn * spin,
                    };
                    let got = touch(
                        floor,
                        &at(0.0, 0.0, 0.0),
                        &Shape::Convex(shape),
                        &place,
                        0.02,
                    );
                    let mut now = names(&got);
                    now.sort_unstable();
                    let all = now.len();
                    now.dedup();
                    assert_eq!(all, now.len(), "{name}: two points with one name");
                    let first = first.get_or_insert_with(|| now.clone());
                    assert_eq!(&now, first, "{name} spot {spot} tick {tick}: {got:?}");
                }
            }
        }
    }
}
