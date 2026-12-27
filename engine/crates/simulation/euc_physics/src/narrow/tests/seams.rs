//! Seams between separate colliders: ground in pieces, each its own shape at its own place, holds a body as
//! ground in one piece does.

use std::sync::Arc;

use super::composites::{least_gap, touch};
use super::edges::{assert_these, depth_below, within, UP};
use super::matrix::{count, hulls, random_shape, KINDS};
use super::*;

const HALF: f32 = 4.0;
const THICK: f32 = 0.5;

/// What one collider of the ground is made of.
enum Piece1 {
    Box(Vec3),
    Hull(Arc<Hull>),
    Mesh(Mesh),
    Field(Field),
}

type Ground = Vec<(Piece1, Placement)>;

impl Piece1 {
    fn shape(&self) -> Shape<'_> {
        match self {
            Piece1::Box(half) => Shape::Convex(Convex::Box {
                half_extents: *half,
            }),
            Piece1::Hull(hull) => Shape::Convex(Convex::Hull(hull)),
            Piece1::Mesh(mesh) => Shape::Mesh(mesh),
            Piece1::Field(field) => Shape::Field(field),
        }
    }
}

/// A sheet of `n` by `n` cells over a square of half width `half`, with `height` at each corner.
fn sheet(n: u32, half: f32, height: impl Fn(f32, f32) -> f32) -> Mesh {
    let side = n + 1;
    let place = |i: u32| i as f32 * 2.0 * half / n as f32 - half;
    let corner = |i: u32| {
        let (x, z) = (place(i % side), place(i / side));
        vec3(x, height(x, z), z)
    };
    let vertices: Vec<Vec3> = (0..side * side).map(corner).collect();
    let mut triangles = Vec::new();
    for i in (0..side * n).filter(|i| i % side != n) {
        triangles.extend([[i, i + side, i + 1], [i + 1, i + side, i + side + 1]]);
    }
    Mesh::new(&vertices, &triangles).unwrap()
}

/// The same as a height field.
fn field(n: u32, half: f32, height: impl Fn(f32, f32) -> f32) -> Field {
    let side = n + 1;
    let place = |i: u32| i as f32 * 2.0 * half / n as f32 - half;
    let heights = (0..side * side).map(|i| height(place(i % side), place(i / side)));
    let size = vec3(2.0 * half, 1.0, 2.0 * half);
    Field::new(side, side, heights.collect(), size, None).unwrap()
}

/// A floor at height 0 cut into `n` by `n` colliders of one kind, or of each in turn.
fn floor(kind: usize, n: u32) -> Ground {
    let half = HALF / n as f32;
    let slab = vec3(half, THICK, half);
    (0..n * n)
        .map(|i| {
            let centre = |i: u32| (2 * i + 1) as f32 * half - HALF;
            let turn = if kind < 4 {
                kind
            } else {
                (i % n + 3 * (i / n)) as usize % 4
            };
            let (piece, y) = match turn {
                0 => (Piece1::Box(slab), -THICK),
                1 => (Piece1::Hull(Arc::new(box_hull(slab))), -THICK),
                2 => (Piece1::Mesh(sheet(4, half, |_, _| 0.0)), 0.0),
                _ => (Piece1::Field(field(4, half, |_, _| 0.0)), 0.0),
            };
            (piece, at(centre(i % n), y, centre(i / n)))
        })
        .collect()
}

/// Every patch between the pieces of `ground`, placed in `world`, and `body`, less the needless.
fn held(
    ground: &Ground,
    world: &Placement,
    body: &Convex<'_>,
    there: &Placement,
    prediction: f32,
) -> Vec<(Vec3, f32)> {
    let pieces: Vec<Placed<'_>> = ground
        .iter()
        .map(|(piece, place)| Placed {
            shape: piece.shape(),
            at: within(world, place),
        })
        .collect();
    let body = Placed {
        shape: Shape::Convex(*body),
        at: *there,
    };
    let (mut memory, mut scratch) = (Weighing::default(), Scratch::new());
    let mut seen = vec![Seen::default(); pieces.len()];
    let mut out = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        for patch in touch(&piece.shape, &piece.at, &body.shape, &body.at, prediction) {
            let points: Vec<Vec3> = patch
                .points()
                .iter()
                .map(|p| piece.at.position + piece.at.rotation.rotate(p.point.on_a))
                .collect();
            let push = Push {
                normal: patch.normal,
                gap: least_gap(&[patch]),
                reach: patch
                    .points()
                    .iter()
                    .map(|p| p.point.gap)
                    .fold(0.0, f32::max),
                points: &points,
            };
            match weigh(
                &pieces,
                i,
                &body,
                &push,
                &mut seen,
                &mut memory,
                &mut scratch,
            ) {
                Weighed::Kept => out.push((patch.normal, push.gap)),
                Weighed::Leaned(n) => out.push((n, push.gap)),
                Weighed::Needless => {}
                Weighed::Turned(t) => out.push((t.normal, t.gap())),
            }
        }
    }
    out
}

/// A floor in separate colliders is a floor, wherever a shape is on it, however it lies and as deep as a
/// tick's fall, with the floor lying any way round.
#[test]
fn a_floor_in_separate_colliders_is_as_smooth_as_a_slab() {
    let mut rng = Rng::stream(47, StreamId(0));
    let hulls = hulls(&mut rng);
    let slab = boxed(HALF, THICK, HALF);
    let mut failures = Vec::new();
    for (floor_kind, name) in ["boxes", "hulls", "meshes", "fields", "mixed"]
        .iter()
        .enumerate()
    {
        let ground = floor(floor_kind, 4);
        for (kind, mover) in KINDS.iter().enumerate() {
            if *mover == "triangle" {
                continue;
            }
            let (mut tilt, mut off, mut bad) = (0.0f32, 0.0f32, 0);
            for case in 0..count(150) {
                let shape = random_shape(&mut rng, kind, &hulls);
                let spin = Quat::from_axis_angle(UP, between(&mut rng, 0.0, TAU));
                let turn = match case % 3 {
                    0 => spin,
                    1 => {
                        let lean = between(&mut rng, 0.0, 0.01);
                        Quat::from_axis_angle(direction(&mut rng), lean) * spin
                    }
                    _ => Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, TAU)),
                };
                let sunk = between(&mut rng, -0.02, 0.015);
                let mut place = |x: f32| x + between(&mut rng, -0.003, 0.003);
                // As often as not a few millimetres either side of a seam.
                let (x, z) = (
                    place(1.3 * (case % 5) as f32 / 4.0),
                    place(-0.7 * (case % 2) as f32),
                );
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
                let up = world.rotation.rotate(UP);
                let whole = find(
                    &slab,
                    &within(&world, &at(0.0, -THICK, 0.0)),
                    &shape,
                    &there,
                    0.02,
                );
                let got = held(&ground, &world, &shape, &there, 0.02);
                let Some(whole) = whole else {
                    bad += usize::from(!got.is_empty());
                    continue;
                };
                let lean = got.iter().map(|p| (p.0 - up).length()).fold(0.0, f32::max);
                let least = got.iter().map(|p| p.1).fold(f32::MAX, f32::min);
                let gap_off = (least - gap(&whole)).abs();
                (tilt, off) = (tilt.max(lean), off.max(gap_off));
                if !(lean < 1e-3 && gap_off < 1e-4) {
                    bad += 1;
                    let ways: Vec<_> = got
                        .iter()
                        .map(|p| (world.rotation.inverse().rotate(p.0), p.1))
                        .collect();
                    failures.push(format!(
                        "{name} {mover} #{case} {on:?}: gap {}: {ways:?}",
                        gap(&whole)
                    ));
                }
            }
            println!("{name} {mover}: tilt {tilt:.1e}, gap off {off:.1e}, {bad} bad");
        }
    }
    for f in failures.iter().take(30) {
        println!("{}", &f[..f.len().min(1500)]);
    }
    assert!(failures.is_empty(), "{}", failures.len());
}

/// Pieces a little higher and lower than each other still hold what lies on them: the push straight up is as
/// long as off the highest that is under it, and each push up stays where the body stands on more than one.
#[test]
fn a_floor_of_uneven_pieces_holds_what_lies_on_it() {
    let mut rng = Rng::stream(59, StreamId(0));
    let hulls = hulls(&mut rng);
    let here = at(0.0, 0.0, 0.0);
    let mut failures = Vec::new();
    for (floor_kind, name) in ["boxes", "hulls", "meshes", "fields", "mixed"]
        .iter()
        .enumerate()
    {
        for step in [1e-5f32, 5e-5, 1e-4, 2e-4, 4e-4] {
            let mut ground = floor(floor_kind, 4);
            for (_, place) in &mut ground {
                place.position.y += between(&mut rng, -step, step);
            }
            for case in 0..count(60) {
                let kind = case % KINDS.len();
                if KINDS[kind] == "triangle" {
                    continue;
                }
                let shape = random_shape(&mut rng, kind, &hulls);
                let lean = between(&mut rng, 0.0, 0.002);
                let spin = Quat::from_axis_angle(UP, between(&mut rng, 0.0, TAU));
                let turn = Quat::from_axis_angle(direction(&mut rng), lean) * spin;
                let sunk = between(&mut rng, -0.005, 0.0);
                let mut place = |x: f32| x + between(&mut rng, -0.003, 0.003);
                let (x, z) = (
                    place(1.3 * (case % 5) as f32 / 4.0),
                    place(-0.7 * (case % 2) as f32),
                );
                let there = Placement {
                    position: vec3(x, depth_below(&shape, turn) + sunk, z),
                    rotation: turn,
                };
                let got = held(&ground, &here, &shape, &there, 0.02);
                // How deep it is in the pieces, by each alone.
                let slab = boxed(HALF * 4.0, THICK, HALF * 4.0);
                let low = find(&slab, &at(0.0, -THICK - step, 0.0), &shape, &there, 0.02);
                let high = find(&slab, &at(0.0, -THICK + step, 0.0), &shape, &there, 0.02);
                let least = got.iter().map(|p| p.1).fold(f32::MAX, f32::min);
                // Nothing it touches pushes it aside.
                let is_up = |p: &(Vec3, f32)| p.1 > 1e-3 || (p.0 - UP).length() < 0.01;
                let is_up = got.iter().all(is_up);
                let is_held = match (low, high) {
                    (Some(low), Some(high)) => {
                        (gap(&high) - 1e-4..=gap(&low) + 1e-4).contains(&least)
                    }
                    _ => true,
                };
                if !(is_up && is_held) {
                    failures.push(format!(
                        "{name} {step:e} {} #{case} {there:?}: {got:?}",
                        KINDS[kind]
                    ));
                }
            }
        }
    }
    for f in failures.iter().take(12) {
        println!("{}", &f[..f.len().min(700)]);
    }
    assert!(failures.is_empty(), "{}", failures.len());
}

/// A step, a wall and a lip between separate colliders are felt.
#[test]
fn a_step_a_wall_and_a_lip_between_colliders_are_felt() {
    let left = vec3(-1.0, 0.0, 0.0);
    let here = at(0.0, 0.0, 0.0);
    let cube = boxed(0.5, 0.5, 0.5);
    let slab = |x: f32, y: f32| Piece1::Box(vec3(x, y, 2.0));
    let low = || (slab(1.0, 0.5), at(-1.0, -0.5, 0.0));
    let ground = [
        // A wall, whose foot is under the floor; a step on the floor's level, by its box and by a mesh.
        vec![
            low(),
            (slab(0.5, 1.5), at(0.5, 0.5, 0.0)),
            (slab(1.0, 0.5), at(-3.0, -0.5, 0.0)),
        ],
        vec![low(), (slab(1.0, 0.5), at(1.0, -0.2, 0.0))],
        vec![
            (Piece1::Mesh(sheet(4, 1.0, |_, _| 0.0)), at(-1.0, 0.0, 0.0)),
            (slab(1.0, 0.5), at(1.0, -0.2, 0.0)),
        ],
        // A wall that stands on the floor.
        vec![
            (slab(3.0, 0.5), at(0.0, -0.5, 0.0)),
            (slab(0.5, 1.0), at(0.5, 1.0, 0.0)),
        ],
    ];
    for (i, ground) in ground.iter().enumerate() {
        let got = held(ground, &here, &cube, &at(-0.49, 0.498, 0.1), 0.02);
        println!("{i}");
        assert_these(&got, &[(UP, -0.002), (left, -0.01)]);
    }
    let lip = vec![low(), (slab(1.0, 0.5), at(1.0, -0.495, 0.0))];
    let got = held(&lip, &here, &cube, &at(-0.499, 0.498, 0.1), 0.02);
    assert_these(&got, &[(UP, -0.002), (left, -0.001)]);
    // Up on it, there is only up.
    let got = held(&lip, &here, &cube, &at(0.3, 0.503, 0.1), 0.02);
    assert_these(&got, &[(UP, -0.002), (UP, 0.003)]);
}

/// A body that comes at a seam fast, seen from as far off as it moves in a tick, with a hair or a hand's
/// breadth of air under it, is told of no wall there.
#[test]
fn a_seam_is_no_wall_to_what_comes_fast() {
    let here = at(0.0, 0.0, 0.0);
    for kind in 0..5 {
        let ground = floor(kind, 2);
        for air in [0.0, 1e-5, 0.005, 0.01, 0.019] {
            for back in [0.02, 0.3, 0.45] {
                let there = at(-0.9 - back, 0.3 + air, 1.0);
                let got = held(&ground, &here, &boxed(0.9, 0.3, 0.7), &there, 0.5);
                assert!(!got.is_empty());
                for p in &got {
                    let lean = (p.0 - UP).length();
                    assert!(lean < 1e-3, "kind {kind}, {air} up, {back} back: {:?}", p.0);
                }
            }
        }
    }
}

/// Terrain tiles that meet at a ridge, in a valley and on a slope hold what lies over the line as one field
/// with the same heights does.
#[test]
fn terrain_in_tiles_is_as_smooth_as_in_one() {
    let mut rng = Rng::stream(53, StreamId(0));
    let hulls = hulls(&mut rng);
    type Height = fn(f32, f32) -> f32;
    let grounds: [(&str, Height); 4] = [
        ("ridge", |x, _| -0.3 * x.abs()),
        ("valley", |x, _| 0.3 * x.abs()),
        ("slope", |x, z| 0.2 * x + 0.1 * z),
        ("saddle", |x, z| 0.2 * x.abs() - 0.2 * z.abs()),
    ];
    let mut failures = Vec::new();
    for (name, height) in grounds {
        let whole = vec![(Piece1::Field(field(8, HALF, height)), at(0.0, 0.0, 0.0))];
        let half = HALF * 0.5;
        let tiles: Ground = [(-half, -half), (half, -half), (-half, half), (half, half)]
            .map(|(x, z)| {
                let tile = field(4, half, |u, v| height(u + x, v + z));
                (Piece1::Field(tile), at(x, 0.0, z))
            })
            .into();
        let (mut touched, mut bad) = (0, 0);
        for case in 0..count(600) {
            let kind = case % (KINDS.len() - 1);
            let shape = random_shape(&mut rng, kind, &hulls);
            let turn = Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, TAU));
            // Over one of the two lines, or where they cross.
            let mut near = |x: f32| between(&mut rng, -x, x);
            let (x, z) = match case % 3 {
                0 => (near(0.3), near(2.0)),
                1 => (near(2.0), near(0.3)),
                _ => (near(0.3), near(0.3)),
            };
            let depth = near(0.02);
            let lie = |y: f32| Placement {
                position: vec3(x, y, z),
                rotation: turn,
            };
            // Down until it is as deep as that.
            let mut y = 5.0;
            for _ in 0..40 {
                let got = touch(
                    &whole[0].0.shape(),
                    &whole[0].1,
                    &Shape::Convex(shape),
                    &lie(y),
                    8.0,
                );
                y -= least_gap(&got).min(4.0) - depth;
            }
            let world = at(0.0, 0.0, 0.0);
            let one = held(&whole, &world, &shape, &lie(y), 0.02);
            let cut = held(&tiles, &world, &shape, &lie(y), 0.02);
            touched += usize::from(!one.is_empty());
            // Nothing pushes it farther, and what is nearest is there the same way; deep in, a shorter push
            // another way does as well.
            let least = |c: &[(Vec3, f32)]| c.iter().copied().min_by(|p, q| p.1.total_cmp(&q.1));
            let is_alike = match (least(&one), least(&cut)) {
                (Some((n, gap)), Some((_, least))) => {
                    let same = |(m, g): &(Vec3, f32)| (*m - n).length() < 0.05 && *g < gap + 1e-3;
                    let is_as_short = gap < -1e-3 && least < gap * 0.3;
                    least > gap.min(0.0) - 1e-3 && (is_as_short || cut.iter().any(same))
                }
                (one, cut) => one.is_none() == cut.is_none(),
            };
            if !is_alike {
                bad += 1;
                failures.push(format!(
                    "{name} {} #{case} {:?}\n  one {one:?}\n  cut {cut:?}",
                    KINDS[kind],
                    lie(y)
                ));
            }
        }
        println!("{name}: {touched} touched, {bad} not alike");
    }
    for f in failures.iter().take(12) {
        println!("{f}");
    }
    assert!(failures.is_empty(), "{}", failures.len());
}

/// A shape some way into rough terrain in tiles, pushed out by what is left of its contacts until none pushes,
/// is out of the ground wherever all of its contacts together would have it out.
#[test]
fn what_is_left_on_rough_tiles_clears_the_ground() {
    const LEFT: f32 = -1.2e-3;
    let mut rng = Rng::stream(105, StreamId(0));
    let hulls = hulls(&mut rng);
    let here = at(0.0, 0.0, 0.0);
    let all = |ground: &Ground, body: &Convex<'_>, there: &Placement, prediction: f32| {
        let mut out = Vec::new();
        for (piece, place) in ground {
            let body = Shape::Convex(*body);
            let patches = touch(&piece.shape(), place, &body, there, prediction);
            out.extend(patches.iter().map(|p| (p.normal, least_gap(&[*p]))));
        }
        out
    };
    let deepest = |c: &[(Vec3, f32)]| c.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1));
    let mut failures = Vec::new();
    let mut touched = 0;
    for case in 0..count(600) {
        let mut b = |to: f32| between(&mut rng, -to, to);
        let k = [b(0.4), b(0.4), b(0.09), b(0.09)];
        let height = move |x: f32, z: f32| {
            let wave = k[2] * (x * 1.7).round() + k[3] * (z * x).clamp(-1.0, 1.0);
            k[0] * x.abs() + k[1] * z.abs() + wave
        };
        let is_field = case % 2 == 0;
        let piece = |n: u32, half: f32, x: f32, z: f32| {
            let height = move |u: f32, w: f32| height(u + x, w + z);
            let piece = match is_field {
                true => Piece1::Field(field(n, half, height)),
                false => Piece1::Mesh(sheet(n, half, height)),
            };
            (piece, at(x, 0.0, z))
        };
        let whole = vec![piece(8, HALF, 0.0, 0.0)];
        let half = HALF * 0.5;
        let tiles: Ground = [(-half, -half), (half, -half), (-half, half), (half, half)]
            .map(|(x, z)| piece(4, half, x, z))
            .into();
        let (x, z) = (b(0.6), b(0.6));
        let kind = case / 2 % (KINDS.len() - 1);
        let shape = random_shape(&mut rng, kind, &hulls);
        let rotation = Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, TAU));
        let lie = |position: Vec3| Placement { position, rotation };
        // Down on it, then some way in.
        let mut start = vec3(x, 4.0, z);
        for _ in 0..60 {
            let gap = deepest(&all(&tiles, &shape, &lie(start), 5.0)).map_or(4.0, |c| c.1);
            if gap < 1e-5 {
                break;
            }
            start.y -= gap.min(4.0) * 0.7;
        }
        let deep = [0.0005, 0.003, 0.015][case / 3 % 3];
        start += vec3(between(&mut rng, -0.3, 1.0), -1.0, 0.0) * deep;
        for reach in [0.002, 0.02, 0.2] {
            let out = |is_weighed: bool| {
                let mut p = start;
                for _ in 0..400 {
                    let contacts = match is_weighed {
                        true => held(&tiles, &here, &shape, &lie(p), reach),
                        false => all(&tiles, &shape, &lie(p), reach),
                    };
                    match deepest(&contacts) {
                        Some((normal, gap)) if gap < -2e-5 => p += normal * (1e-5 - gap),
                        _ => break,
                    }
                }
                deepest(&all(&whole, &shape, &lie(p), reach)).map_or(0.0, |c| c.1)
            };
            let (before, now) = (out(false), out(true));
            touched += 1;
            if before > LEFT && now < LEFT {
                failures.push(format!(
                    "{} #{case} from {reach}, {start:?} {rotation:?}: left {now}, with all {before}",
                    KINDS[kind]
                ));
            }
        }
    }
    println!("{touched} poses");
    for f in failures.iter().take(12) {
        println!("{f}");
    }
    assert!(failures.is_empty(), "{}", failures.len());
}
