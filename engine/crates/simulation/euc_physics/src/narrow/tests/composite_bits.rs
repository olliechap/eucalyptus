//! Composites: the same answer wherever and however often it is asked, and nothing but sense from input
//! that has none.

use std::sync::Arc;

use super::composites::{mesh_of, touch};
use super::edges::floor_mesh;
use super::*;

/// Rough ground by `+ - * /` alone.
fn ground(rng: &mut Rng) -> (Mesh, Field, Compound) {
    let heights: Vec<f32> = (0..81).map(|_| between(rng, 0.0, 0.25)).collect();
    let mesh = floor_mesh(rng, |x, z| 0.0625 * x * x - 0.125 * z);
    let field = Field::new(9, 9, heights, vec3(4.0, 1.0, 4.0), Some(vec![1 << 9, 2])).unwrap();
    let hull = Arc::new(box_hull(vec3(0.5, 0.25, 0.5)));
    let piece = |i: i32| {
        let place = at((i % 4) as f32 - 1.5, 0.0, (i / 4) as f32 - 1.5);
        let half_extents = vec3(0.5, 0.25, 0.5);
        match i % 3 {
            0 => (place, Piece::Hull(hull.clone())),
            1 => (place, Piece::Sphere { radius: 0.4 }),
            _ => (place, Piece::Box { half_extents }),
        }
    };
    (
        mesh,
        field,
        Compound::new((0..16).map(piece).collect()).unwrap(),
    )
}

/// A shape near the middle of the ground, in whole steps of a power of two so that it can be moved
/// exactly.
fn over(rng: &mut Rng, case: usize) -> (Convex<'static>, Placement) {
    let shape = match case % 5 {
        0 => ball(0.3),
        1 => capsule(0.3, 0.2),
        2 => boxed(0.4, 0.2, 0.3),
        3 => cylinder(0.2, 0.3),
        _ => Convex::Triangle([
            vec3(-0.5, 0.0, -0.4),
            vec3(0.0, 0.1, 0.5),
            vec3(0.5, 0.0, -0.4),
        ]),
    };
    let mut c = |x: f32| (between(rng, -x, x) * 4096.0).round() / 4096.0;
    let position = vec3(c(1.5), 0.375 + c(0.25), c(1.5));
    let rotation = Quat {
        x: c(0.5),
        y: c(1.0),
        z: c(0.5),
        w: 1.0,
    };
    (shape, Placement { position, rotation })
}

fn put(hash: &mut blake3::Hasher, patches: &[Patch]) {
    let mut one = |v: Vec3| {
        for f in [v.x, v.y, v.z] {
            hash.update(&f.to_bits().to_le_bytes());
        }
    };
    for p in patches {
        one(p.normal);
        for q in p.points() {
            one(q.point.on_a);
            one(q.point.on_b);
            one(vec3(q.point.gap, 0.0, 0.0));
        }
    }
    for q in patches.iter().flat_map(|p| p.points()) {
        hash.update(format!("{:?} {:?}", q.parts, q.point.feature).as_bytes());
    }
}

/// The bits are the same in a debug and a release build, on every target, a kilometre out, with a
/// scratch other shapes have used, and either shape first finds the same.
#[test]
fn the_composite_bits_are_the_golden_ones() {
    let mut rng = Rng::stream(51, StreamId(0));
    let (mesh, field, compound) = ground(&mut rng);
    let table = mesh_of(&box_hull(vec3(0.5, 0.25, 0.5)));
    let mut used = Scratch::new();
    let mut hash = blake3::Hasher::new();
    let mut found = 0;
    let far = vec3(1024.0, -512.0, 1000.0);
    for case in 0..1200 {
        let (convex, place) = over(&mut rng, case);
        let below = [
            Shape::Mesh(&mesh),
            Shape::Field(&field),
            Shape::Compound(&compound),
        ][case / 5 % 3];
        let above = match case % 40 {
            7 => Shape::Mesh(&table),
            23 => Shape::Compound(&compound),
            _ => Shape::Convex(convex),
        };
        let here = at(0.0, 0.0, 0.0);
        let got = touch(&below, &here, &above, &place, 0.05);
        assert_eq!(
            got,
            contacts(&below, &here, &above, &place, 0.05, &[], &mut used)
        );
        let there = Placement {
            position: place.position + far,
            ..place
        };
        let away = at(far.x, far.y, far.z);
        assert_eq!(
            got,
            contacts(&below, &away, &above, &there, 0.05, &[], &mut used)
        );
        found += usize::from(!got.is_empty());
        put(&mut hash, &got);
        put(
            &mut hash,
            contacts(&above, &place, &below, &here, 0.05, &[], &mut used),
        );
        // A tick later, a little way on.
        let place = Placement {
            position: place.position + vec3(1.0 / 1024.0, -1.0 / 2048.0, 0.0),
            ..place
        };
        put(
            &mut hash,
            contacts(&below, &here, &above, &place, 0.05, &got, &mut used),
        );
    }
    assert!(found > 600, "{found}");
    assert_eq!(
        &hash.finalize().to_hex()[..32],
        "919cec6fa4bbba01d4c916810e4dc6bf"
    );
}

/// Two convex shapes by way of the composites are the kernel's own contact.
#[test]
fn two_convex_shapes_are_the_kernels() {
    let mut rng = Rng::stream(52, StreamId(0));
    let mut found = 0;
    for case in 0..500 {
        let (a, mut at_a) = over(&mut rng, case % 5);
        let (b, mut at_b) = over(&mut rng, case / 5 % 5);
        at_a.position *= 0.25;
        at_b.position *= 0.25;
        let got = touch(&Shape::Convex(a), &at_a, &Shape::Convex(b), &at_b, 0.1);
        let Some(whole) = find(&a, &at_a, &b, &at_b, 0.1) else {
            assert!(got.is_empty());
            continue;
        };
        found += 1;
        assert!(got.len() == 1 && got[0].normal == whole.normal, "{case}");
        let points: Vec<_> = got[0].points().iter().map(|p| p.point).collect();
        assert_eq!(points, whole.points());
    }
    assert!(found > 100, "{found}");
}

#[test]
fn bad_surfaces_and_compounds_are_refused() {
    let corners = [Vec3::ZERO, vec3(1.0, 0.0, 0.0), vec3(0.0, 0.0, 1.0)];
    let error = |v: &[Vec3], t: &[[u32; 3]]| Mesh::new(v, t).err();
    assert_eq!(error(&corners, &[]), Some(SurfaceError::Count));
    assert_eq!(error(&corners, &[[0, 1, 3]]), Some(SurfaceError::Index));
    let nan = [corners[0], vec3(f32::NAN, 0.0, 0.0), corners[2]];
    assert_eq!(error(&nan, &[[0, 1, 2]]), Some(SurfaceError::NotFinite));
    let field = |rows, cols, heights: Vec<f32>, size, holes| {
        Field::new(rows, cols, heights, size, holes).err()
    };
    let size = vec3(1.0, 1.0, 1.0);
    assert_eq!(
        field(1, 4, vec![0.0; 4], size, None),
        Some(SurfaceError::Count)
    );
    assert_eq!(
        field(2, 2, vec![0.0; 5], size, None),
        Some(SurfaceError::Length)
    );
    assert_eq!(
        field(2, 2, vec![0.0; 4], size, Some(vec![])),
        Some(SurfaceError::Length)
    );
    assert_eq!(
        field(2, 2, vec![f32::INFINITY; 4], size, None),
        Some(SurfaceError::NotFinite)
    );
    assert_eq!(
        field(2, 2, vec![0.0; 4], vec3(f32::NAN, 1.0, 1.0), None),
        Some(SurfaceError::NotFinite)
    );
    assert_eq!(Compound::new(vec![]).err(), Some(SurfaceError::Count));
    let lost = at(f32::NAN, 0.0, 0.0);
    let piece = Piece::Sphere { radius: 1.0 };
    assert_eq!(
        Compound::new(vec![(lost, piece)]).err(),
        Some(SurfaceError::NotFinite)
    );
}

/// Triangles with no area are never touched and leave their neighbours as they were, and places that are
/// none give nothing.
#[test]
fn degenerate_triangles_and_places_give_nothing() {
    let v = [
        vec3(-1.0, 0.0, -1.0),
        vec3(-1.0, 0.0, 1.0),
        vec3(1.0, 0.0, 1.0),
        vec3(1.0, 0.0, -1.0),
        Vec3::ZERO,
    ];
    let mesh = Mesh::new(&v, &[[0, 1, 2], [0, 4, 2], [3, 3, 3], [0, 2, 3]]).unwrap();
    let floor = Shape::Mesh(&mesh);
    let here = at(0.0, 0.0, 0.0);
    for shape in [
        ball(0.3),
        boxed(0.3, 0.3, 0.3),
        capsule(0.0, 0.3),
        ball(0.0),
    ] {
        let shape = Shape::Convex(shape);
        let got = touch(&floor, &here, &shape, &at(0.05, 0.0, 0.0), 0.02);
        let sense = |p: &Patch| (p.normal.length() - 1.0).abs() < 1e-5;
        assert!(got.iter().all(sense), "{got:?}");
        assert!(got
            .iter()
            .flat_map(|p| p.points())
            .all(|p| p.parts[0] % 3 == 0));
        for x in [f32::NAN, f32::INFINITY, 1e30] {
            assert!(touch(&floor, &here, &shape, &at(x, 0.0, 0.0), 0.02).is_empty());
            assert!(touch(&floor, &at(0.0, x, 0.0), &shape, &here, 0.02).is_empty());
        }
        let turn = Placement {
            rotation: Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
            ..here
        };
        assert!(touch(&floor, &turn, &shape, &here, 0.02).is_empty());
        assert!(touch(&floor, &here, &shape, &here, f32::NAN).is_empty());
    }
    let got = touch(
        &floor,
        &here,
        &Shape::Convex(ball(0.3)),
        &at(0.05, 0.299, 0.0),
        0.02,
    );
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].points().len(), 1);
    assert!((got[0].normal - vec3(0.0, 1.0, 0.0)).length() < 1e-6);
}
