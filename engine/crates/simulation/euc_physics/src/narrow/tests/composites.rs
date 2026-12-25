//! Meshes, height fields and compounds against the solids they stand for, and against every part tried
//! one by one.

use super::matrix::{count, hulls, random_pair, random_shape, KINDS};
use super::reference::{judge, Ref};
use super::*;

/// A hull's faces cut into triangles: a closed mesh round the same solid.
pub(super) fn mesh_of(hull: &Hull) -> Mesh {
    let mut triangles = Vec::new();
    for f in 0..hull.faces.len() {
        let ring = hull.ring(f);
        for i in 1..ring.len() - 1 {
            triangles.push([ring[0].0, ring[i].0, ring[i + 1].0].map(u32::from));
        }
    }
    Mesh::new(&hull.vertices, &triangles).unwrap()
}

/// A box of eight flush boxes.
fn cut_box(h: Vec3) -> Compound {
    let half = h * 0.5;
    let pieces = (0..8).map(|i| {
        let s = |bit: usize, size: f32| if i >> bit & 1 == 1 { size } else { -size };
        let place = at(s(0, half.x), s(1, half.y), s(2, half.z));
        (place, Piece::Box { half_extents: half })
    });
    Compound::new(pieces.collect()).unwrap()
}

pub(super) fn touch(
    a: &Shape<'_>,
    at_a: &Placement,
    b: &Shape<'_>,
    at_b: &Placement,
    prediction: f32,
) -> Vec<Patch> {
    contacts(a, at_a, b, at_b, prediction, &[], &mut Scratch::new()).to_vec()
}

pub(super) fn least_gap(patches: &[Patch]) -> f32 {
    let points = patches.iter().flat_map(|p| p.points());
    points.map(|p| p.point.gap).fold(f32::MAX, f32::min)
}

const PREDICTION: f32 = 0.1;
/// Overlaps no deeper than this are held to the solid's own way out: a mesh's, and a compound's. Deeper,
/// the triangle or piece on which it would be found may not be reached at all, or only its edges have it,
/// which a blocked piece does not try.
const SHALLOW: [f32; 2] = [0.05, 0.01];
/// How far a composite's gap may be from its solid's, in metres: normals within 1e-4 of each other are
/// one, which moves the far side of a metre-wide shape that much.
const SOLID_BAR: f32 = 1e-4;

/// Holds `pieces`, which stand for `solid`, to the kernel's contact for the solid itself.
fn same_as_solid(
    names: &str,
    pieces: &Shape<'_>,
    solid: &Convex<'_>,
    b: &Convex<'_>,
    [at_a, at_b]: [&Placement; 2],
    worst: &mut [f32; 2],
) -> Option<String> {
    let whole = find(solid, at_a, b, at_b, PREDICTION);
    let got = touch(pieces, at_a, &Shape::Convex(*b), at_b, PREDICTION);
    let Some(whole) = whole else {
        return (!got.is_empty()).then(|| format!("{names}: {got:?} where nothing is near"));
    };
    let truth = gap(&whole);
    let shallow = SHALLOW[usize::from(matches!(pieces, Shape::Compound(_)))];
    if truth < -shallow {
        return None;
    }
    let off = (least_gap(&got) - truth).abs();
    let kind = usize::from(truth < 0.0);
    worst[kind] = worst[kind].max(off);
    // Another way out than the solid's, for a part the solid's way out already clears.
    let ways = got
        .iter()
        .filter(|p| (p.normal - whole.normal).length() > 0.01)
        .filter(|p| p.points().iter().any(|q| q.point.gap < -SOLID_BAR))
        .count();
    let nearest = got
        .iter()
        .min_by(|p, q| least_gap(&[**p]).total_cmp(&least_gap(&[**q])));
    let turned = nearest.map_or(9.0, |p| (p.normal - whole.normal).length());
    let good = off <= SOLID_BAR && (truth < 1e-3 || turned < 1e-2) && ways == 0;
    (!good).then(|| {
        format!("{names}: {truth} off {off:e}, normal off {turned:e}, {ways} others\n  {b:?} {at_a:?} {at_b:?}")
    })
}

#[test]
fn a_closed_mesh_touches_as_the_solid_it_bounds() {
    let mut rng = Rng::stream(31, StreamId(0));
    let hulls = hulls(&mut rng);
    let meshes: Vec<Mesh> = hulls.iter().map(mesh_of).collect();
    let mut failures = Vec::new();
    for (kb, name) in KINDS.iter().enumerate() {
        if *name == "triangle" {
            // A sheet has no inside to be in front of the mesh with.
            continue;
        }
        let mut worst = [0.0; 2];
        for case in 0..count(200) {
            let i = case % hulls.len();
            let solid = Convex::Hull(&hulls[i]);
            let b = random_shape(&mut rng, kb, &hulls);
            let (at_a, at_b) = random_pair(&mut rng, &solid, &b, Vec3::ZERO);
            let mesh = Shape::Mesh(&meshes[i]);
            failures.extend(same_as_solid(
                &format!("mesh {name}"),
                &mesh,
                &solid,
                &b,
                [&at_a, &at_b],
                &mut worst,
            ));
        }
        println!(
            "mesh {name}: apart {:.1e}, overlapping {:.1e} m off",
            worst[0], worst[1]
        );
    }
    for f in failures.iter().take(10) {
        println!("{}", &f[..f.len().min(700)]);
    }
    assert!(failures.is_empty(), "{}", failures.len());
}

#[test]
fn a_box_in_pieces_touches_as_one() {
    let mut rng = Rng::stream(32, StreamId(0));
    let hulls = hulls(&mut rng);
    let mut failures = Vec::new();
    let cases = count(200);
    for (kb, name) in KINDS.iter().enumerate() {
        let mut worst = [0.0; 2];
        for _ in 0..cases {
            let mut size = || between(&mut rng, 0.2, 1.2);
            let h = vec3(size(), size(), size());
            let pieces = cut_box(h);
            let solid = Convex::Box { half_extents: h };
            let b = random_shape(&mut rng, kb, &hulls);
            let (at_a, at_b) = random_pair(&mut rng, &solid, &b, Vec3::ZERO);
            if *name == "triangle" && find(&solid, &at_a, &b, &at_b, 0.0).is_some() {
                // Nothing a sheet cuts into is a shallow overlap.
                continue;
            }
            let pieces = Shape::Compound(&pieces);
            failures.extend(same_as_solid(
                name,
                &pieces,
                &solid,
                &b,
                [&at_a, &at_b],
                &mut worst,
            ));
        }
        println!(
            "cut box {name}: apart {:.1e}, overlapping {:.1e} m off",
            worst[0], worst[1]
        );
    }
    for f in failures.iter().take(10) {
        println!("{}", &f[..f.len().min(700)]);
    }
    // A way out between an edge of a hull and one of a piece is not tried: 2 of 700,000, by up to
    // 0.6 mm.
    assert!(failures.len() * 50_000 <= cases, "{}", failures.len());
}

/// Heights any way at all, a metre a cell or so.
fn rough_field(rng: &mut Rng, holes: bool) -> Field {
    let (rows, cols) = (20u32, 37u32);
    let heights = (0..rows * cols).map(|_| between(rng, 0.0, 0.5)).collect();
    let bits = (0..(rows - 1) * (cols - 1)).map(|_| rng.f32() < 0.2);
    let mut words = vec![0u32; ((rows - 1) * (cols - 1)).div_ceil(32) as usize];
    for (i, hole) in bits.enumerate() {
        words[i / 32] |= u32::from(hole) << (i % 32);
    }
    let size = vec3(36.0, 2.0, 19.0);
    Field::new(rows, cols, heights, size, holes.then_some(words)).unwrap()
}

/// The same triangles as a mesh, and which of the field's each is.
fn field_as_mesh(field: &Field) -> (Mesh, Vec<u32>) {
    let surface = super::super::surface::Surface::Field(field);
    let mut names = Vec::new();
    surface.walk(&surface.bounds(), &mut |t| names.push(t));
    names.sort_unstable();
    let corners = names
        .iter()
        .flat_map(|t| surface.triangle(*t).map(|p| p.f32()));
    let corners: Vec<Vec3> = corners.collect();
    let triangles: Vec<[u32; 3]> = (0..names.len() as u32)
        .map(|i| [3 * i, 3 * i + 1, 3 * i + 2])
        .collect();
    (Mesh::new(&corners, &triangles).unwrap(), names)
}

/// A height field knows its neighbours by row and column, and a mesh by its corners' places, so each
/// holds the other to what lies round an edge, corner and hole.
#[test]
fn a_height_field_is_the_mesh_of_its_triangles() {
    let mut rng = Rng::stream(33, StreamId(0));
    let hulls = hulls(&mut rng);
    let (mut touched, mut apart, mut worst) = (0, 0, 0.0f32);
    for holes in [false, true] {
        let field = rough_field(&mut rng, holes);
        let (mesh, names) = field_as_mesh(&field);
        for case in 0..count(600) {
            let shape = random_shape(&mut rng, case % 7, &hulls);
            let mut place = |x: f32| between(&mut rng, -x, x);
            // Clear of the border, which only a height field takes to go on.
            let on = vec3(place(14.0), 1.0 + place(1.0), place(6.0));
            let there = Placement {
                position: on,
                rotation: Quat::from_axis_angle(direction(&mut rng), between(&mut rng, 0.0, TAU)),
            };
            let here = at(0.0, 0.0, 0.0);
            let shape = Shape::Convex(shape);
            let one = touch(&Shape::Field(&field), &here, &shape, &there, 0.05);
            let two = touch(&Shape::Mesh(&mesh), &here, &shape, &there, 0.05);
            touched += usize::from(!one.is_empty());
            let points = |patches: &[Patch], name: &dyn Fn(u32) -> u32| -> Vec<(u32, f32)> {
                let all = patches.iter().flat_map(|p| p.points());
                all.map(|p| (name(p.parts[0]), p.point.gap)).collect()
            };
            let one = points(&one, &|t| t);
            let two = points(&two, &|t| names[t as usize]);
            let same = one.len() == two.len()
                && one
                    .iter()
                    .zip(&two)
                    .all(|(p, q)| p.0 == q.0 && (p.1 - q.1).abs() < 1e-5);
            // The mesh's corners are rounded to `f32`, which may tip a tie.
            apart += usize::from(!same);
            for (p, q) in one.iter().zip(&two).filter(|_| same) {
                worst = worst.max((p.1 - q.1).abs());
            }
        }
    }
    println!("field against mesh: {touched} touched, {apart} not alike, gaps {worst:.1e} m off");
    assert!(
        touched > count(600) / 2 && apart * 100 <= touched,
        "{apart} of {touched}"
    );
}

/// Every composite against every shape it can meet, each way round, the solver's view of the shape
/// matrix's composite rows: apart, the gap is that of the nearest pair of parts, each pair tried by
/// itself and judged by the reference, so nothing near is missed and nothing is made up.
#[test]
fn every_composite_pair_finds_the_nearest_of_its_parts() {
    let mut rng = Rng::stream(34, StreamId(0));
    let hulls = hulls(&mut rng);
    let field = {
        let heights = (0..81).map(|_| between(&mut rng, 0.0, 0.3)).collect();
        Field::new(9, 9, heights, vec3(8.0, 1.0, 8.0), None).unwrap()
    };
    let mesh = mesh_of(&hulls[3]);
    let mut pieces = Vec::new();
    for kind in [0, 1, 2, 3, 2, 1] {
        let piece = match random_shape(&mut rng, kind, &hulls) {
            Convex::Sphere { radius } => Piece::Sphere {
                radius: radius * 0.4,
            },
            Convex::Capsule {
                half_height,
                radius,
            } => Piece::Capsule {
                half_height: half_height * 0.4,
                radius,
            },
            Convex::Box { half_extents } => Piece::Box {
                half_extents: half_extents * 0.4,
            },
            _ => Piece::Cylinder {
                half_height: 0.3,
                radius: 0.2,
            },
        };
        let p = direction(&mut rng) * 0.6;
        pieces.push((
            turned(
                p.x,
                p.y,
                p.z,
                direction(&mut rng),
                between(&mut rng, 0.0, TAU),
            ),
            piece,
        ));
    }
    pieces.push((
        at(0.0, 0.9, 0.0),
        Piece::Hull(std::sync::Arc::new(hulls[1].clone())),
    ));
    let compound = Compound::new(pieces.clone()).unwrap();
    let whole = |s: &Shape<'_>, at: &Placement| -> Vec<(u32, Vec<Vec3>, Placement)> {
        use super::super::surface::Surface;
        let sheet = |s: Surface<'_>| {
            let mut names = Vec::new();
            s.walk(&s.bounds(), &mut |t| names.push(t));
            names
                .into_iter()
                .map(|t| (t, s.triangle(t).map(|p| p.f32()).to_vec(), *at))
                .collect()
        };
        match s {
            Shape::Mesh(m) => sheet(Surface::Mesh(m)),
            Shape::Field(f) => sheet(Surface::Field(f)),
            Shape::Convex(_) => vec![(0, Vec::new(), *at)],
            Shape::Compound(_) => (0..pieces.len())
                .map(|i| {
                    let own = pieces[i].0;
                    let place = Placement {
                        position: at.position + at.rotation.rotate(own.position),
                        rotation: at.rotation * own.rotation,
                    };
                    (i as u32, Vec::new(), place)
                })
                .collect(),
        }
    };
    let mut checked = [[0; 10]; 10];
    let mut worst = 0.0f32;
    let names = ["mesh", "field", "compound"];
    for case in 0..count(12).min(400) * 100 {
        let (ka, kb) = (case % 10, case / 10 % 10);
        // Two height fields cannot face each other.
        if (ka < 7 && kb < 7) || (ka, kb) == (8, 8) {
            continue;
        }
        let convex = [ka, kb].map(|k| random_shape(&mut rng, k.min(6), &hulls));
        let shape = |k: usize, i: usize| match k {
            7 => Shape::Mesh(&mesh),
            8 => Shape::Field(&field),
            9 => Shape::Compound(&compound),
            _ => Shape::Convex(convex[i]),
        };
        let (a, b) = (shape(ka, 0), shape(kb, 1));
        // A height field's front is up, and what meets it is above.
        let away = if ka == 8 || kb == 8 {
            let up = 3.0;
            vec3(
                between(&mut rng, -0.5, 0.5),
                if kb == 8 { -up } else { up },
                between(&mut rng, -0.5, 0.5),
            )
        } else {
            direction(&mut rng) * 4.0
        };
        let turn = |k: usize, rng: &mut Rng| match k {
            8 => Quat::IDENTITY,
            _ => Quat::from_axis_angle(direction(rng), between(rng, 0.0, TAU)),
        };
        let at_a = Placement {
            position: Vec3::ZERO,
            rotation: turn(ka, &mut rng),
        };
        let mut at_b = Placement {
            position: away,
            rotation: turn(kb, &mut rng),
        };
        let mut scratch = Scratch::new();
        let mut nearest_at = |at_b: &Placement| {
            let mut nearest = f32::MAX;
            for (i, corners_a, place_a) in &whole(&a, &at_a) {
                for (j, corners_b, place_b) in &whole(&b, at_b) {
                    let part = |s: &Shape<'_>, i: u32, corners: &[Vec3], k: usize| -> Convex<'_> {
                        match s {
                            Shape::Convex(_) => convex[k],
                            Shape::Compound(_) => pieces[i as usize].1.convex(),
                            _ => Convex::Triangle([corners[0], corners[1], corners[2]]),
                        }
                    };
                    let (p, q) = (part(&a, *i, corners_a, 0), part(&b, *j, corners_b, 1));
                    if let Some(c) = contact(&p, place_a, &q, place_b, 10.0, &mut scratch)
                        && gap(&c) < nearest
                    {
                        nearest = gap(&c);
                        let refs = [
                            Ref::new(&p, place_a, Vec3::ZERO),
                            Ref::new(&q, place_b, Vec3::ZERO),
                        ];
                        let j = judge(&refs[0], &refs[1], &c);
                        assert!(j.too_wide.max(j.too_narrow) < 1e-6, "{j:?}");
                    }
                }
            }
            nearest
        };
        // Moved in by less than the gap, so they stay clear, to a hair short of or past the prediction.
        let goal = between(&mut rng, 0.0, 0.12);
        for _ in 0..4 {
            let step = (nearest_at(&at_b) - goal).max(0.0);
            at_b.position -= away * (step / away.length());
        }
        let nearest = nearest_at(&at_b);
        let got = touch(&a, &at_a, &b, &at_b, 0.1);
        let name = |k: usize| if k < 7 { KINDS[k] } else { names[k - 7] };
        if nearest > 0.1 {
            assert!(got.is_empty(), "{} {}: {got:?}", name(ka), name(kb));
            continue;
        }
        let off = (least_gap(&got) - nearest).abs();
        assert!(
            off < 1e-5,
            "{} {} #{case}: {nearest} {got:?}",
            name(ka),
            name(kb)
        );
        for p in got.iter().flat_map(|p| p.points()) {
            assert!(p.point.gap >= nearest - 1e-5 && p.point.gap <= 0.1);
        }
        worst = worst.max(off);
        checked[ka][kb] += 1;
    }
    for (ka, row) in checked.iter().enumerate() {
        for (kb, n) in row.iter().enumerate() {
            assert!(
                (ka < 7 && kb < 7) || (ka, kb) == (8, 8) || *n > 0,
                "{ka} {kb}"
            );
        }
    }
    println!("{checked:?}, gaps {worst:.1e} m off");
}
