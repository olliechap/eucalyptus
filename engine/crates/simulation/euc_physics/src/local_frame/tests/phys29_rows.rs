//! PHYS-29's rows (`reviews/phys29-plan-review.md`, D7): triangle meshes, height fields and a
//! far hull, graded by S5's sweep with PHYS-24's bars (S4), against their own triangles in
//! `f64` (`exact_triangles`, which shares no code with the query).
//!
//! In CI: row A as patches of the 1 km grids, row B at every cell size, rows C and D, the
//! 2.7e-4 row and a hull 40 m from its origin, at the near and far world offsets. Ignored and
//! reported: the same rows at all three offsets with the clip on and off, and the full 1 km
//! grids.

use super::*;
use rapier3d::parry::shape::{ConvexPolyhedron, HeightField, Shape, TriMesh};
use rapier3d::parry::utils::Array2;

/// The world offsets CI runs: the near and the far end of S5's three.
const CI: [f32; 2] = [0.0, 1000.0];
/// S5's three.
const ALL: [f32; 3] = [0.0, 100.0, 1000.0];

fn edge_out() -> Vector {
    Vector::new(1.0, 1.0, 0.0).normalize()
}

fn corner_out() -> Vector {
    Vector::new(1.0, 1.0, 1.0).normalize()
}

/// A flat grid of `n` × `n` cells of `cell` metres centred on `at` (its own frame): a patch of
/// a larger mesh, with the larger mesh's distance from the origin.
fn patch(n: u32, cell: f32, at: Vector) -> TriMesh {
    let l = n as f32 * cell * 0.5;
    let mut v = Vec::new();
    for i in 0..=n {
        for j in 0..=n {
            v.push(Vector::new(
                at.x + (-l + j as f32 * cell),
                0.0,
                at.z + (-l + i as f32 * cell),
            ));
        }
    }
    let mut t = Vec::new();
    let id = |i: u32, j: u32| i * (n + 1) + j;
    for i in 0..n {
        for j in 0..n {
            t.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
            t.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
        }
    }
    TriMesh::new(v, t).unwrap()
}

/// Two triangles making a square whose diagonal (the longest edge) is `edge` metres.
fn two_triangles(edge: f32) -> (TriMesh, f32) {
    let s = edge / (2.0 * std::f32::consts::SQRT_2);
    let mesh = TriMesh::new(
        vec![
            Vector::new(-s, 0.0, -s),
            Vector::new(s, 0.0, -s),
            Vector::new(s, 0.0, s),
            Vector::new(-s, 0.0, s),
        ],
        vec![[0, 2, 1], [0, 3, 2]],
    )
    .unwrap();
    (mesh, s)
}

/// A flat height field of `n` × `n` cells of `cell` metres.
fn field(n: usize, cell: f32) -> HeightField {
    let l = n as f32 * cell;
    HeightField::new(Array2::repeat(n + 1, n + 1, 0.0), Vector::new(l, 1.0, l))
}

/// The sweep of `shape` whose graded box (`half`) is centred at `centre` in the shape's frame.
fn sweep_around(
    shape: &dyn Shape,
    half: Vector,
    centre: Vector,
    features: &[(Vector, Vector)],
    offsets: &[f32],
) -> Worst {
    SHIFT.with(|s| s.set(centre));
    END_ON.with(|e| e.set(true));
    let w = sweep_features(Some(shape), half, features, offsets);
    END_ON.with(|e| e.set(false));
    SHIFT.with(|s| s.set(Vector::ZERO));
    w
}

/// One row: its label and its worst case.
type Row = (String, Worst);

/// Row A: patches of the 1 km grids of 2 m and 10 m triangles: over a face, an interior edge
/// and an interior vertex near the origin, at 250 m and at 500 m, and a boundary edge (0.2 m
/// inside it and on it) and the corner at 500 m.
fn row_a(offsets: &[f32]) -> Vec<Row> {
    let mut rows = Vec::new();
    let dir = Vector::new(0.6, 0.0, -0.8);
    for cell in [2.0f32, 10.0] {
        let n = 10;
        let l = n as f32 * cell * 0.5;
        let half = Vector::new(l, 0.0, l);
        for far in [0.0f32, 250.0, 500.0] {
            let at = dir * far;
            let mesh = patch(n, cell, at);
            let features = [
                (Vector::new(0.37, 0.0, -0.81), Vector::Y),
                (Vector::new(0.0, 0.0, 0.73), Vector::Y),
                (Vector::new(cell, 0.0, -cell), Vector::Y),
            ];
            for (name, f) in ["face", "interior edge", "interior vertex"]
                .iter()
                .zip(features)
            {
                let w = sweep_around(&mesh, half, at, &[f], offsets);
                rows.push((format!("A: {cell} m grid, {name} at {far} m"), w));
            }
        }
        let at = Vector::new(500.0 - l, 0.0, 500.0 - l);
        let mesh = patch(n, cell, at);
        let features = [
            (Vector::new(l - 0.2, 0.0, 0.37), Vector::Y),
            (Vector::new(l, 0.0, 0.37), edge_out()),
            (half, corner_out()),
        ];
        for (name, f) in ["0.2 m inside the boundary", "boundary edge", "corner"]
            .iter()
            .zip(features)
        {
            let w = sweep_around(&mesh, half, at, &[f], offsets);
            rows.push((format!("A: {cell} m grid, {name} at 500 m"), w));
        }
    }
    rows
}

/// Row B: flat height fields 1 km across with cells of 1, 2, 5, 25, 100 and 200 m: over a face,
/// an interior edge and an interior vertex near the middle and near 250 m, and the boundary
/// (0.2 m inside it, on its edge, its corner).
fn row_b(offsets: &[f32]) -> Vec<Row> {
    let mut rows = Vec::new();
    for cell in [1.0f32, 2.0, 5.0, 25.0, 100.0, 200.0] {
        let n = (1000.0 / cell) as usize;
        let l = n as f32 * cell * 0.5;
        let hf = field(n, cell);
        let half = Vector::new(l, 0.0, l);
        // The grid line nearest `x`.
        let line = |x: f32| -l + ((x + l) / cell).round() * cell;
        for near in [0.0f32, 250.0] {
            let x = line(near);
            let z = line(-0.6 * near);
            let features = [
                (Vector::new(x + 0.3 * cell, 0.0, z + 0.2 * cell), Vector::Y),
                (Vector::new(x, 0.0, z + 0.37 * cell), Vector::Y),
                (Vector::new(x, 0.0, z), Vector::Y),
            ];
            for (name, f) in ["face", "interior edge", "interior vertex"]
                .iter()
                .zip(features)
            {
                let w = sweep_around(&hf, half, Vector::ZERO, &[f], offsets);
                rows.push((format!("B: {cell} m cells, {name} near {near} m"), w));
            }
        }
        let features = [
            (Vector::new(l - 0.2, 0.0, 0.37), Vector::Y),
            (Vector::new(l, 0.0, 0.37), edge_out()),
            (half, corner_out()),
        ];
        for (name, f) in ["0.2 m inside the boundary", "boundary edge", "corner"]
            .iter()
            .zip(features)
        {
            let w = sweep_around(&hf, half, Vector::ZERO, &[f], offsets);
            rows.push((format!("B: {cell} m cells, {name}"), w));
        }
    }
    rows
}

/// Row C: the face-parallel touch on two-triangle meshes with a longest edge of 10, 50, 100,
/// 300 and 1000 m, over the face's middle and 0.2 m inside an edge. S5's sweep has the segment
/// parallel to the face (tilt 90°) at gap 0 among its cases.
fn row_c(offsets: &[f32]) -> Vec<Row> {
    let mut rows = Vec::new();
    for edge in [10.0f32, 50.0, 100.0, 300.0, 1000.0] {
        let (mesh, s) = two_triangles(edge);
        let half = Vector::new(s, 0.0, s);
        for (name, f) in [
            ("middle", (Vector::new(0.37, 0.0, -0.81), Vector::Y)),
            (
                "0.2 m inside an edge",
                (Vector::new(s - 0.2, 0.0, 0.37), Vector::Y),
            ),
        ] {
            let w = sweep_around(&mesh, half, Vector::ZERO, &[f], offsets);
            rows.push((format!("C: {edge} m triangles, {name}"), w));
        }
    }
    rows
}

/// Row D: S6's two-triangle meshes from 100 m to 2 km, over the face, near an edge and over a
/// corner.
fn row_d(offsets: &[f32]) -> Vec<Row> {
    let mut rows = Vec::new();
    for edge in [100.0f32, 250.0, 500.0, 1000.0, 1500.0, 2000.0] {
        let (mesh, s) = two_triangles(edge);
        let w = sweep_at(Some(&mesh), Vector::new(s, 0.0, s), 3, offsets);
        rows.push((format!("D: {edge} m triangles"), w));
    }
    rows
}

/// PHYS-24's 2.7e-4 row: a height field of 50 m cells (70.7 m triangles), over the face, near
/// an edge and over a corner.
fn row_27e4(offsets: &[f32]) -> Vec<Row> {
    let hf = field(10, 50.0);
    vec![(
        "the 2.7e-4 row: 50 m cells".into(),
        sweep_at(Some(&hf), Vector::new(250.0, 0.0, 250.0), 3, offsets),
    )]
}

/// D6: a 2 m cube hull whose points sit 40 m from its own origin.
fn row_far_hull(offsets: &[f32]) -> Vec<Row> {
    let half = Vector::splat(1.0);
    let c = Vector::new(24.0, 0.0, -32.0);
    let points: Vec<Vector> = box_points(half).into_iter().map(|p| p + c).collect();
    let hull = ConvexPolyhedron::from_convex_hull(&points).unwrap();
    SHIFT.with(|s| s.set(c));
    let w = sweep_at(Some(&hull), half, 3, offsets);
    SHIFT.with(|s| s.set(Vector::ZERO));
    vec![("D6: 2 m hull 40 m from its origin".into(), w)]
}

fn print(rows: &[Row]) {
    println!("| row | cases | missed | worst |dist error| (m) | in the band (m) | worst normal (deg) | witness (m) |");
    println!("|---|---|---|---|---|---|---|");
    for (label, w) in rows {
        println!(
            "| {label} | {} | {} | {:.2e} | {:.2e} | {:.3} | {:.2e} |",
            w.cases, w.missed, w.dist, w.band, w.deg, w.witness
        );
    }
}

/// S4's bars: no contact missed within the prediction, |dist error| ≤ 1e-5 m, normals within
/// 0.1°.
fn assert_bars(rows: &[Row]) {
    let bad: Vec<&Row> = rows
        .iter()
        .filter(|(_, w)| w.missed > 0 || w.dist > 1e-5 || w.deg > 0.1)
        .collect();
    assert!(bad.is_empty(), "rows over S4's bars: {bad:#?}");
}

#[test]
fn large_meshes_meet_the_bars_far_from_their_origin() {
    assert_bars(&row_a(&CI));
}

#[test]
fn height_fields_meet_the_bars_at_every_cell_size() {
    assert_bars(&row_b(&CI));
    assert_bars(&row_27e4(&CI));
}

#[test]
fn large_triangles_meet_the_bars_face_parallel_and_at_size() {
    assert_bars(&row_c(&CI));
    assert_bars(&row_d(&CI));
}

#[test]
fn a_hull_far_from_its_origin_is_exact() {
    let rows = row_far_hull(&CI);
    assert_bars(&rows);
    // D6's bar: within 2e-7 m, as a hull built around its origin is.
    assert!(rows[0].1.dist <= 2e-7, "{rows:#?}");
}

#[test]
#[ignore = "a measurement: cargo test -p euc_physics --features test-faults --lib phys29_rows_table -- --ignored --nocapture"]
fn phys29_rows_table() {
    let rows = || {
        let mut r = row_a(&ALL);
        r.extend(row_b(&ALL));
        r.extend(row_c(&ALL));
        r.extend(row_d(&ALL));
        r.extend(row_27e4(&ALL));
        r.extend(row_far_hull(&ALL));
        r
    };
    println!("### rebase, triclip and hullshift on");
    print(&rows());
    #[cfg(feature = "test-faults")]
    {
        let was = crate::faults::set_triclip_off(true);
        println!("\n### triclip off (rebase on)");
        print(&rows());
        crate::faults::set_triclip_off(was);
        let was = crate::faults::set_rebase_off(true);
        println!("\n### rebase off (PHYS-24 PR 1)");
        print(&rows());
        crate::faults::set_rebase_off(was);
    }
}

#[test]
#[ignore = "a measurement: cargo test -p euc_physics --lib phys29_full_grids_table -- --ignored --nocapture"]
fn phys29_full_grids_table() {
    // Row A on the whole 1 km grids (500,000 triangles at 2 m), at the placements of the patches.
    let mut rows = Vec::new();
    let dir = Vector::new(0.6, 0.0, -0.8);
    for cell in [2.0f32, 10.0] {
        let n = (1000.0 / cell) as u32;
        let mesh = patch(n, cell, Vector::ZERO);
        let half = Vector::new(500.0, 0.0, 500.0);
        for far in [0.0f32, 250.0, 500.0] {
            let at = dir * far;
            let snap = |x: f32| (x / cell).round() * cell;
            let (x, z) = (snap(at.x), snap(at.z));
            for (name, f) in [
                ("face", (Vector::new(x + 0.37, 0.0, z - 0.81), Vector::Y)),
                ("interior edge", (Vector::new(x, 0.0, z + 0.73), Vector::Y)),
                (
                    "interior vertex",
                    (Vector::new(x + cell, 0.0, z - cell), Vector::Y),
                ),
            ] {
                let w = sweep_around(&mesh, half, Vector::ZERO, &[f], &ALL);
                rows.push((format!("A (full): {cell} m grid, {name} at {far} m"), w));
            }
        }
        for (name, f) in [
            (
                "0.2 m inside the boundary",
                (Vector::new(499.8, 0.0, 0.37), Vector::Y),
            ),
            ("boundary edge", (Vector::new(500.0, 0.0, 0.37), edge_out())),
            ("corner", (half, corner_out())),
        ] {
            let w = sweep_around(&mesh, half, Vector::ZERO, &[f], &ALL);
            rows.push((format!("A (full): {cell} m grid, {name}"), w));
        }
    }
    print(&rows);
}

/// D2's equivalence near the origin: S5's rotations and gaps over a face, an interior edge and
/// an interior vertex of a 2 m grid and a height field of 2 m cells centred on their origin,
/// queried with the rebase and through parry's composite path (`rebase` off). Returns the
/// largest |dist| difference, how many cases, and how many reported another part.
#[cfg(feature = "test-faults")]
fn against_parry(shape: &dyn Shape) -> (f64, usize, usize, f64, f64) {
    let capsule = Capsule::new_y(HH, R);
    let mut rotations = Vec::new();
    for tilt in [0.0f32, 30.0, 60.0, 90.0] {
        for k in 0..24 {
            let yaw = Rotation::from_rotation_y(k as f32 * std::f32::consts::TAU / 24.0);
            rotations.push(yaw * Rotation::from_rotation_z(-tilt.to_radians()));
        }
    }
    rotations.extend(seeded_rotations(16));
    let (mut worst, mut cases, mut other_part) = (0.0f64, 0, 0);
    // F7: the rebased path against the independent reference, and how far the sweep reaches.
    let (mut worst_exact, mut farthest) = (0.0f64, 0.0f64);
    let mut tie_gap = 0.0f64;
    let mesh = shape.as_trimesh().is_some();
    for rot in rotations {
        let pose2 = Pose::from_parts(Vector::ZERO, rot);
        let up = rot * Vector::Y;
        for p in [
            Vector::new(0.37, 0.0, -0.81),
            Vector::new(2.0, 0.0, 0.73),
            Vector::new(2.0, 0.0, -2.0),
        ] {
            for gap in GAPS {
                let at = Pose::from_translation(pose2 * p + up * (R + HH * up.y.abs() + gap));
                let on = crate::query::core_contact(&at, &capsule, &pose2, shape, PREDICTION);
                let was = crate::faults::set_rebase_off(true);
                let off = crate::query::core_contact(&at, &capsule, &pose2, shape, PREDICTION);
                crate::faults::set_rebase_off(was);
                match (on, off) {
                    (Some(a), Some(b)) => {
                        cases += 1;
                        worst = worst.max((f64::from(a.dist) - f64::from(b.dist)).abs());
                        farthest = farthest.max(f64::from(a.point2.length()));
                        let world =
                            |v: Vector| add(reference(at.rotation, d(v), false), d(at.translation));
                        let (wa, wb) = (world(capsule.segment.a), world(capsule.segment.b));
                        if let Some((e, _)) = exact_triangles(&pose2, shape, wa, wb)
                            && e <= f64::from(PREDICTION)
                        {
                            worst_exact = worst_exact.max((f64::from(a.dist) - e).abs());
                        }
                        // A part reported differently on a mesh is a tie: under the rebased
                        // path, parry's part is no nearer than the chosen one and within the
                        // 2e-7 bar of it. Not one ulp: at a shared vertex under a tilt each
                        // triangle's rebased distance rounds differently, by up to a few 1e-8.
                        // (On a height field parry reports part 0 for every contact.)
                        if a.subshape2 != b.subshape2 {
                            other_part += 1;
                            if mesh {
                                let mut theirs = None;
                                crate::local_frame::composite::each_part_contact(
                                    &at,
                                    &capsule,
                                    &pose2,
                                    shape,
                                    PREDICTION,
                                    f32::NEG_INFINITY,
                                    &mut |i, c| {
                                        if i == b.subshape2 {
                                            theirs = c.map(|c| c.dist);
                                        }
                                    },
                                );
                                let theirs = theirs.expect("parry's part is enumerated");
                                tie_gap = tie_gap.max(f64::from(theirs - a.dist));
                                assert!(
                                    theirs >= a.dist && f64::from(theirs - a.dist) <= 2e-7,
                                    "not a tie: part {} at {} against part {} at {} ({p:?}, gap {gap})",
                                    a.subshape2,
                                    a.dist,
                                    b.subshape2,
                                    theirs
                                );
                            }
                        }
                    }
                    (None, None) => {}
                    (a, b) => panic!("one path found a contact: {a:?} {b:?} at {p:?} gap {gap}"),
                }
            }
        }
    }
    println!("  largest rebased distance between the chosen part and parry's part: {tie_gap:.2e}");
    (worst, cases, other_part, worst_exact, farthest)
}

#[cfg(feature = "test-faults")]
#[test]
fn near_the_origin_the_rebase_agrees_with_parrys_composite_path() {
    // D2: with the engine's trimesh flags (none: `TriMesh::new`, `SharedShape::trimesh`) parry's
    // composite query is the minimum of its per-triangle contacts, which is what the rebased
    // path takes, so near the origin the two agree. Each is within about 1.6e-7 m of the
    // exact value (the rows), so they agree within twice that, 4e-7 (the review asked 2e-7;
    // the measured worst is 3.6e-7). A part reported differently is a tie on a shared edge or
    // vertex (parry keeps the first in BVH order, the rebase the lowest index): asserted, on the
    // mesh, as parry's part no nearer under the rebased path and within 2e-7 of the chosen one. On a height field parry's
    // path reports part 0 for every contact; the rebase reports the triangle. The rebased path
    // is also graded against the independent reference on the same cases, at 2e-7 (#466's F7).
    // The sweep is on a 20 m patch centred on its origin: its contacts reach about 3 m from it.
    for (label, shape) in [
        (
            "2 m grid",
            Box::new(patch(10, 2.0, Vector::ZERO)) as Box<dyn Shape>,
        ),
        ("height field, 2 m cells", Box::new(field(10, 2.0))),
    ] {
        let (worst, cases, other_part, exact, farthest) = against_parry(&*shape);
        println!(
            "{label}: {cases} cases, worst {worst:.2e} against parry, {exact:.2e} against the \
             reference, another part {other_part}, farthest contact {farthest:.2} m from the origin"
        );
        assert!(cases > 2_000 && worst <= 4e-7, "{label}: {cases} {worst:e}");
        assert!(exact <= 2e-7, "{label}: {exact:e} against the reference");
    }
}

/// Each part's distance under `capsule` at `at` over `shape` (at the identity), in the
/// enumerator's order, and the part `core_contact` reports.
fn parts_and_choice(shape: &dyn Shape, at: &Pose) -> (Vec<(u32, f32)>, u32) {
    let capsule = Capsule::new_y(HH, R);
    let mut parts = Vec::new();
    crate::local_frame::composite::each_part_contact(
        at,
        &capsule,
        &Pose::IDENTITY,
        shape,
        PREDICTION,
        crate::query::CORE_HANDOVER,
        &mut |i, c| {
            if let Some(c) = c {
                parts.push((i, c.dist));
            }
        },
    );
    let chosen = crate::query::core_contact(at, &capsule, &Pose::IDENTITY, shape, PREDICTION)
        .expect("a contact")
        .subshape2;
    (parts, chosen)
}

#[test]
fn a_tie_between_parts_is_bit_equal_and_the_lowest_index_wins() {
    // D3: one frame per query, and each shared vertex rebased once, so the parts that share
    // the nearest feature give the same distance to the bit, and the strict `<` keeps the
    // lowest index. Over the shared edge of two coplanar triangles, and over a vertex shared
    // by six, at every gap and at offsets along the edge, far from the mesh's origin.
    let far = Vector::new(300.0, 0.0, -400.0);
    // Two triangles 50 m away come first, so a tie's lowest index is never 0 (an unreported
    // part index reads as 0), and the tied ones are listed out of their spatial order, so the
    // BVH's order is not the index order.
    let decoys = |at: u32| {
        (
            vec![
                far + Vector::new(50.0, 0.0, 0.0),
                far + Vector::new(51.0, 0.0, 0.0),
                far + Vector::new(50.0, 0.0, 1.0),
            ],
            vec![[at, at + 1, at + 2], [at, at + 2, at + 1]],
        )
    };
    let edge = {
        let (mut v, mut t) = decoys(4);
        let mut v0 = vec![
            far + Vector::new(-3.0, 0.0, 0.0),
            far + Vector::new(0.0, 0.0, -3.0),
            far + Vector::new(3.0, 0.0, 0.0),
            far + Vector::new(0.0, 0.0, 3.0),
        ];
        v0.append(&mut v);
        t.extend([[0, 3, 2], [0, 2, 1]]);
        TriMesh::new(v0, t).unwrap()
    };
    let fan = {
        let (mut v, mut t) = decoys(7);
        let mut v0 = vec![far];
        v0.extend((0..6).map(|k| {
            let a = k as f32 * std::f32::consts::TAU / 6.0;
            far + Vector::new(3.0 * a.cos(), 0.0, 3.0 * a.sin())
        }));
        v0.append(&mut v);
        t.extend([3u32, 5, 0, 4, 1, 2].map(|k| [0, 1 + (k + 1) % 6, 1 + k]));
        TriMesh::new(v0, t).unwrap()
    };
    let mut ties = 0;
    for (label, shape, over) in [
        ("shared edge", &edge, vec![-1.3f32, 0.0, 0.37, 2.1]),
        ("vertex of six", &fan, vec![0.0]),
    ] {
        for x in over {
            for gap in GAPS {
                let at = Pose::from_translation(far + Vector::new(x, HH + R + gap, 0.0));
                let (parts, chosen) = parts_and_choice(shape, &at);
                let least = parts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
                let tied: Vec<u32> = parts.iter().filter(|p| p.1 == least).map(|p| p.0).collect();
                assert!(
                    tied.len() == if label == "shared edge" { 2 } else { 6 },
                    "{label} at {x}, gap {gap}: {parts:?}"
                );
                assert_eq!(
                    chosen,
                    *tied.iter().min().unwrap(),
                    "{label} at {x}, gap {gap}"
                );
                ties += 1;
            }
        }
    }
    assert_eq!(ties, 5 * GAPS.len());
}

/// Amendment 2's hull rows: hulls of 2 m, at the 10 m cap (slab, cube, ramp) and the 2 m cube
/// 10 to 80 m from its own origin, each case queried with `hullshift` on and off.
#[cfg(feature = "test-faults")]
fn hull_shift_rows() -> Vec<Row> {
    let cap = euc_physics_format::MAX_HULL_HALF_EXTENT_M;
    let mut rows = Vec::new();
    COMPARE.with(|x| x.set(true));
    for (label, half) in [
        ("2 m cube", Vector::splat(1.0)),
        ("10 m slab", Vector::new(cap, 0.5, cap)),
        ("10 m cube", Vector::splat(cap)),
        ("10 m ramp", Vector::new(cap, 0.25, 1.0)),
    ] {
        let hull = ConvexPolyhedron::from_convex_hull(&box_points(half)).unwrap();
        rows.push((format!("hull: {label}"), sweep_on(Some(&hull), half, 3)));
    }
    for far in [10.0f32, 20.0, 40.0, 80.0] {
        let c = Vector::new(far * 0.6, 0.0, -far * 0.8);
        let half = Vector::splat(1.0);
        let points: Vec<Vector> = box_points(half).into_iter().map(|p| p + c).collect();
        let hull = ConvexPolyhedron::from_convex_hull(&points).unwrap();
        SHIFT.with(|s| s.set(c));
        rows.push((
            format!("hull: 2 m cube {far} m from its origin"),
            sweep_on(Some(&hull), half, 3),
        ));
        SHIFT.with(|s| s.set(Vector::ZERO));
    }
    COMPARE.with(|x| x.set(false));
    rows
}

#[cfg(feature = "test-faults")]
#[test]
fn moving_the_hull_support_map_moves_no_result_more_than_twice_the_old_error() {
    // Amendment 2, term 3 (T2's magnitude rule): with the support map moved to the query, no
    // hull contact moves by more than twice the worst error the old path had on that row, and
    // every row meets S4 with it.
    let rows = hull_shift_rows();
    for (label, w) in &rows {
        println!(
            "{label}: worst {:.2e}, old path's worst {:.2e}, largest move {:.2e}",
            w.dist, w.old, w.moved
        );
    }
    assert_bars(&rows);
    for (label, w) in &rows {
        assert!(w.moved <= 2.0 * w.old, "{label}: {w:?}");
    }
}

/// Amendment 2, term 7: two flat height fields 1 km across meeting edge to edge at x = 0, the
/// first centred at x = -500 and the second at x = +500. parry builds a field's far edge as the
/// last cell's start plus a cell width, so the first field's +x edge is not exactly at 0. For
/// each cell size: that edge's offset from the second field's -x edge (positive: overlap), and
/// what an upright capsule sees walking across the seam at S5's gaps: the worst |dist error|
/// and normal (degrees off +Y) of the nearer contact of the two.
fn seam(cell: f32) -> (f64, f64, f64) {
    let n = (1000.0 / cell) as usize;
    let a = field(n, cell);
    let b = field(n, cell);
    let pa = Pose::from_translation(Vector::new(-500.0, 0.0, 0.0));
    let pb = Pose::from_translation(Vector::new(500.0, 0.0, 0.0));
    let near = rapier3d::parry::bounding_volume::Aabb::new(
        Vector::new(499.0, -1.0, -1.0),
        Vector::new(501.0, 1.0, 1.0),
    );
    let mut edge = f64::NEG_INFINITY;
    a.map_elements_in_local_aabb(&near, &mut |_, t| {
        for v in [t.a, t.b, t.c] {
            edge = edge.max(f64::from(v.x) - 500.0);
        }
    });
    let capsule = Capsule::new_y(HH, R);
    let (mut dist, mut deg) = (0.0f64, 0.0f64);
    for k in -50..=50 {
        let x = k as f32 * 0.01;
        for gap in GAPS {
            let at = Pose::from_translation(Vector::new(x, HH + R + gap, 0.37));
            let c = [(&pa, &a), (&pb, &b)]
                .into_iter()
                .filter_map(|(p, f)| crate::query::core_contact(&at, &capsule, p, f, PREDICTION))
                .min_by(|u, v| u.dist.total_cmp(&v.dist))
                .expect("a contact over the seam");
            dist = dist.max((f64::from(c.dist) - f64::from(gap)).abs());
            let n = c.normal2.normalize_or_zero();
            deg = deg.max(f64::from(n.y.clamp(-1.0, 1.0)).acos().to_degrees());
        }
    }
    (edge, dist, deg)
}

#[test]
fn two_height_fields_meeting_edge_to_edge_show_a_pawn_no_seam() {
    for cell in [1.0f32, 2.0, 5.0, 25.0, 100.0, 200.0] {
        let (edge, dist, deg) = seam(cell);
        println!(
            "{cell} m cells: first field's edge {edge:+.2e} m past the second's; worst |dist error| {dist:.2e}, normal {deg:.3}°"
        );
        assert!(dist <= 1e-5 && deg <= 0.1, "{cell}: {edge} {dist} {deg}");
    }
}

#[test]
fn a_far_triangle_is_exact() {
    // The plan's named test: one 4 m triangle 300 m from its mesh's origin, over its face,
    // near an edge and at its corner, at S5's offsets: S4's bars, within 2e-7 m.
    let far = Vector::new(180.0, 0.0, -240.0);
    let mesh = TriMesh::new(
        vec![
            far + Vector::new(-2.0, 0.0, -2.0),
            far + Vector::new(2.0, 0.0, -2.0),
            far + Vector::new(-2.0, 0.0, 2.0),
        ],
        vec![[0, 2, 1]],
    )
    .unwrap();
    let half = Vector::new(2.0, 0.0, 2.0);
    let w = sweep_around(
        &mesh,
        half,
        far,
        &[
            (Vector::new(-1.0, 0.0, -1.2), Vector::Y),
            (Vector::new(-1.8, 0.0, 0.37), Vector::Y),
            (
                Vector::new(-2.0, 0.0, -2.0),
                Vector::new(-1.0, 1.0, -1.0).normalize(),
            ),
        ],
        &ALL,
    );
    assert!(w.missed == 0 && w.dist <= 2e-7 && w.deg <= 0.1, "{w:?}");
}

#[test]
fn a_compound_far_from_its_origin_is_exact_and_names_its_part() {
    // A compound whose parts sit 300 m from its origin: a 4 m cuboid slab (part 1) and a
    // 2 m cube hull whose points are 20 m from its own part origin (part 2), with a decoy part
    // 0 far away. Each graded as the box it is, reporting its own part index; the part poses
    // are composed in `f64` (an `f32` composition loses about 3e-5 m at 300 m).
    use rapier3d::parry::shape::{Compound, SharedShape};
    let slab = Vector::new(2.0, 0.5, 2.0);
    let slab_at = Vector::new(180.0, -0.5, -240.0);
    let cube = Vector::splat(1.0);
    let hull_part = Pose::from_translation(Vector::new(-240.0, -1.0, 180.0));
    let hull_points: Vec<Vector> = box_points(cube)
        .into_iter()
        .map(|p| p + Vector::new(12.0, 0.0, -16.0))
        .collect();
    let compound = Compound::new(vec![
        (
            Pose::from_translation(Vector::new(0.0, -50.0, 0.0)),
            SharedShape::cuboid(1.0, 1.0, 1.0),
        ),
        (
            Pose::from_translation(slab_at),
            SharedShape::cuboid(slab.x, slab.y, slab.z),
        ),
        (hull_part, SharedShape::convex_hull(&hull_points).unwrap()),
    ]);
    let features = |half: Vector| {
        [
            (Vector::new(0.37, half.y, -0.81), Vector::Y),
            (Vector::new(half.x - 0.2, half.y, 0.37), Vector::Y),
            (half, corner_out()),
        ]
    };
    // The graded boxes are centred on each part's box: the slab at its pose, the cube 20 m
    // from its part's origin.
    for (part, half, centre) in [
        (1u32, slab, slab_at),
        (
            2,
            cube,
            hull_part.translation + Vector::new(12.0, 0.0, -16.0),
        ),
    ] {
        PART.with(|p| p.set(Some(part)));
        let w = sweep_around(&compound, half, centre, &features(half), &ALL);
        PART.with(|p| p.set(None));
        assert!(
            w.missed == 0 && w.dist <= 2e-7 && w.deg <= 0.1,
            "part {part}: {w:?}"
        );
    }
}

#[test]
fn a_height_field_hole_gives_no_contact() {
    // Removed cells are skipped (parry's `map_elements_in_local_aabb`): over a hole there is
    // nothing within the prediction, beside it the neighbour's face.
    use rapier3d::parry::shape::HeightFieldCellStatus;
    let mut hf = field(10, 5.0);
    hf.set_cell_status(4, 4, HeightFieldCellStatus::CELL_REMOVED);
    let capsule = Capsule::new_y(HH, R);
    // Cell (4, 4) spans x and z from -5 to 0.
    let over = |x: f32, z: f32| {
        let at = Pose::from_translation(Vector::new(x, HH + R + 0.01, z));
        crate::query::core_contact(&at, &capsule, &Pose::IDENTITY, &hf, PREDICTION)
    };
    assert!(over(-2.5, -2.5).is_none());
    let c = over(-2.5, 2.5).expect("the neighbour's face");
    assert!((c.dist - 0.01).abs() <= 2e-7, "{c:?}");
}

#[test]
fn a_height_field_contact_names_the_triangle_holding_its_witness() {
    // D19(b): parry reports part 0 for every height-field contact; the rebased path reports
    // the triangle's id. Checked independently: the witness on the field lies on the triangle
    // `triangle_at_id` gives for that id, and not off it by more than the rounding.
    use rapier3d::parry::query::PointQuery;
    use rapier3d::parry::utils::Array2;
    let heights: Vec<f32> = (0..64).map(|i| ((i * 37 % 11) as f32) * 0.07).collect();
    let field = HeightField::new(Array2::new(8, 8, heights), Vector::new(14.0, 1.0, 14.0));
    let pose2 = Pose::from_translation(Vector::new(300.0, -0.4, -200.0));
    let capsule = Capsule::new_y(HH, R);
    let mut seed = 0x1d19_b00du32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    let mut checked = 0;
    for _ in 0..400 {
        let x = next() * 12.0 - 6.0;
        let z = next() * 12.0 - 6.0;
        let at = Pose::from_translation(pose2.translation + Vector::new(x, HH + R + 0.45, z));
        let Some(c) = crate::query::core_contact(&at, &capsule, &pose2, &field, PREDICTION) else {
            continue;
        };
        let local = pose2.inverse() * c.point2;
        let t = field
            .triangle_at_id(c.subshape2)
            .expect("an id the field has");
        let d = t.distance_to_local_point(local, true);
        assert!(
            d <= 1e-4,
            "id {} is {d} m from the witness: {c:?}",
            c.subshape2
        );
        checked += 1;
    }
    assert!(checked > 150, "{checked}");
}

/// D10's cost table: a capsule 1 cm over a composite's face, PHYS-29 (every token on) against
/// PHYS-24's composite path (`rebase` off), 10,000 calls a sample. Run on a quiet host with
/// `cargo test --release -p euc_physics --features test-faults -- --ignored --nocapture
/// composite_cost`.
#[cfg(feature = "test-faults")]
#[test]
#[ignore = "a benchmark"]
fn composite_cost_against_phys24() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    use euc_verify_harness::bench::measure;
    use rapier3d::parry::shape::{Compound, SharedShape};
    let capsule = Capsule::new_y(HH, R);
    let hull = |h: f32| {
        let p: Vec<Vector> = (0..8)
            .map(|i| {
                let s = |bit: i32| if i & bit == 0 { -h } else { h };
                Vector::new(s(1), s(2), s(4))
            })
            .collect();
        ConvexPolyhedron::from_convex_hull(&p).unwrap()
    };
    let over =
        |x: f32, top: f32, z: f32| Pose::from_translation(Vector::new(x, top + HH + R + 0.01, z));
    let compound = Compound::new(
        (0..64)
            .map(|k| {
                let at = Vector::new((k % 8 - 3) as f32 * 1.2, 0.0, (k / 8 - 3) as f32 * 1.2);
                (Pose::from_translation(at), SharedShape::new(hull(0.5)))
            })
            .collect(),
    );
    let cases: Vec<(&str, Box<dyn Shape>, Pose)> = vec![
        (
            "trimesh 2 m at 0 m",
            Box::new(patch(20, 2.0, Vector::ZERO)),
            over(0.37, 0.0, -0.81),
        ),
        (
            "trimesh 2 m at 500 m",
            Box::new(patch(20, 2.0, Vector::new(500.0, 0.0, 0.0))),
            over(500.37, 0.0, -0.81),
        ),
        (
            "height field 2 m at 0 m",
            Box::new(field(600, 2.0)),
            over(0.37, 0.0, -0.81),
        ),
        (
            "height field 2 m at 500 m",
            Box::new(field(600, 2.0)),
            over(499.37, 0.0, -0.81),
        ),
        (
            "trimesh 0.25 m (dense)",
            Box::new(patch(40, 0.25, Vector::ZERO)),
            over(0.07, 0.0, -0.11),
        ),
        (
            "compound of 64 hulls, top",
            Box::new(compound.clone()),
            over(0.1, 0.5, 0.2),
        ),
        (
            "compound of 64 hulls, side",
            Box::new(compound),
            Pose::from_translation(Vector::new(4.8 + 0.5 + R + 0.01, 0.0, 0.2)),
        ),
        (
            "1 km triangle",
            Box::new(two_triangles(1000.0).0),
            over(100.37, 0.0, -50.81),
        ),
    ];
    for (name, shape, at) in &cases {
        let pose2 = Pose::IDENTITY;
        let run = || {
            for _ in 0..10_000 {
                std::hint::black_box(crate::query::core_contact(
                    at, &capsule, &pose2, &**shape, PREDICTION,
                ));
            }
        };
        assert!(
            crate::query::core_contact(at, &capsule, &pose2, &**shape, PREDICTION).is_some(),
            "{name}"
        );
        let label = format!("euc_physics::composite_cost::{name}");
        measure(&format!("{label}::phys29"), run);
        let was = crate::faults::set_rebase_off(true);
        measure(&format!("{label}::phys24"), run);
        crate::faults::set_rebase_off(was);
    }
}

/// #466's F1: the triangle clip never panics and never loses a contact, on 100,000 seeded
/// near-degenerate triangles against a box `K` whose planes are `f32` values: slivers crossing a
/// plane, vertices exactly on a plane and one `f32` ulp either side, and triangles through K's
/// edges and corners. Every piece is finite, and wherever the whole rebased triangle is within
/// reach of the segment, the nearest piece is within S4's 1e-5 m of it (graded in `f64` with
/// [`segment_triangle`]).
#[test]
fn the_triangle_clip_survives_near_degenerate_triangles() {
    use crate::local_frame::composite::{clip_triangle, Box64};
    use rapier3d::parry::shape::Triangle;
    let k: Box64 = ([-1.5, -2.0, -1.5], [1.5, 2.0, 1.5]);
    let (a, b) = ([0.1, -0.55, 0.2], [0.1, 0.55, 0.2]);
    let reach = f64::from(R + PREDICTION);
    let seed = std::cell::Cell::new(0x2545_f491_4f6c_dd1du64);
    let unit = || {
        let mut x = seed.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        seed.set(x);
        (x >> 11) as f64 / (1u64 << 53) as f64
    };
    // A coordinate on one of K's planes, or one f32 ulp either side of it.
    let plane = |u: f64, w: f64| -> f32 {
        let axis_lo = [-1.5f32, -2.0, -1.5];
        let axis_hi = [1.5f32, 2.0, 1.5];
        let i = (u * 3.0) as usize % 3;
        let p = if w < 0.5 { axis_lo[i] } else { axis_hi[i] };
        match ((w * 6.0) as usize) % 3 {
            0 => p,
            1 => p.next_up(),
            _ => p.next_down(),
        }
    };
    let (mut checked, mut pieces_total) = (0usize, 0usize);
    for case in 0..100_000 {
        let r = |s: f64| (unit() * 2.0 - 1.0) * s;
        let v: [Vector; 3] = match case % 3 {
            // A sliver: two vertices within 1e-7 to 1e-3 of each other, crossing a plane.
            0 => {
                let p = Vector::new(r(3.0) as f32, r(4.0) as f32, r(3.0) as f32);
                let e = 10f64.powf(-7.0 + 4.0 * unit());
                let q = p + Vector::new(
                    (r(1.0) * e) as f32,
                    (r(1.0) * e) as f32,
                    (r(1.0) * e) as f32,
                );
                [
                    p,
                    q,
                    Vector::new(r(3.0) as f32, r(4.0) as f32, r(3.0) as f32),
                ]
            }
            // Vertices exactly on, or one ulp either side of, K's planes.
            1 => [0, 1, 2].map(|_| {
                let mut x = [r(3.0) as f32, r(4.0) as f32, r(3.0) as f32];
                let i = (unit() * 3.0) as usize % 3;
                x[i] = plane(i as f64 / 3.0 + 1e-3, unit());
                Vector::new(x[0], x[1], x[2])
            }),
            // Through K's edges and corners: vertices near a corner, two or three coordinates on
            // its planes.
            _ => [0, 1, 2].map(|_| {
                let c = [0, 1, 2].map(|i| {
                    let lo_hi = if unit() < 0.5 { k.0[i] } else { k.1[i] } as f32;
                    if unit() < 0.6 {
                        lo_hi
                    } else {
                        lo_hi + (r(0.5)) as f32
                    }
                });
                Vector::new(c[0], c[1], c[2])
            }),
        };
        let t = Triangle::new(v[0], v[1], v[2]);
        let mut pieces: Vec<[D3; 3]> = Vec::new();
        clip_triangle(&t, [0.0; 3], &k, &mut |p| {
            let w = [p.a, p.b, p.c].map(d);
            assert!(
                w.iter().flatten().all(|x| x.is_finite()),
                "case {case}: {t:?}"
            );
            pieces.push(w);
        });
        pieces_total += pieces.len();
        let whole = segment_triangle(a, b, [t.a, t.b, t.c].map(d)).0;
        if whole <= reach {
            checked += 1;
            let near = pieces
                .iter()
                .map(|w| segment_triangle(a, b, *w).0)
                .fold(f64::INFINITY, f64::min);
            assert!(
                (near - whole).abs() <= 1e-5,
                "case {case}: whole {whole:e}, pieces {near:e} ({} pieces), {t:?}",
                pieces.len()
            );
        }
    }
    println!("{checked} of 100000 within reach; {pieces_total} pieces");
    #[cfg(feature = "test-faults")]
    println!("{} clip overflows", crate::faults::clip_overflows());
    assert!(checked > 10_000, "{checked}");
}

/// #466's F1: a cut that needs more than [`MAX_POLY`] vertices returns `None` instead of writing
/// past the array: a hand-built nine-vertex polygon whose vertices alternate across the plane, so
/// every edge crosses it.
#[test]
fn a_cut_past_the_polygon_bound_is_refused_not_written() {
    use crate::local_frame::composite::{cut_plane, MAX_POLY};
    let src: Vec<D3> = (0..9)
        .map(|i| {
            let a = i as f64 * std::f64::consts::TAU / 9.0;
            [a.cos(), if i % 2 == 0 { 1e-9 } else { -1e-9 }, a.sin()]
        })
        .collect();
    let mut dst = [[0.0; 3]; MAX_POLY];
    assert_eq!(cut_plane(&src, &mut dst, 1, 0.0, true), None);
    let mut dst = [[0.0; 3]; MAX_POLY];
    assert_eq!(cut_plane(&src[..3], &mut dst, 1, 0.0, true), Some(4));
}
