//! PHYS-30's rows (D30 of `reviews/phys29-plan-review.md`): a single cuboid, hull, round cuboid
//! and round hull, the core's low end over the shape's own face, edge and corner, at core gaps
//! from 0.1 m down to `CORE_EXACT_GAP`, at world offsets 0 and 500 m, graded against the box in
//! `f64` (`exact`) at PHYS-29's PR 1 bars: the normal within 0.1° and the distance within
//! 2e-7 m. With the handover at `CORE_HANDOVER` (the `test-faults` switch `phys30`) the rows
//! between 1e-2 and `CORE_EXACT_GAP` fall back to the whole capsule's query, which misses them
//! at edges and corners.

use super::*;
use crate::query::CORE_EXACT_GAP;
use rapier3d::parry::shape::{ConvexPolyhedron, RoundShape, Shape, Triangle};

/// Core gaps: 0.1 m down to 0.1 mm above `CORE_EXACT_GAP`. Nearer it, the f32 placement 500 m
/// out (about 3e-5 m) can put the core under it, and such a case hands over, as at any threshold.
const CORE_GAPS: [f32; 5] = [1e-1, 3e-2, 1e-2, 5e-3, CORE_EXACT_GAP + 1e-4];

/// The core's low end `core_gap` from `feature` (box-local, on the inner box `half`) along
/// `out`, the core running away from it, against `shape` at `pose` moved by `offset`, graded
/// against the box `half` grown by `border` in `f64`. A round shape's core gap is to its inner
/// shape, as `core_contact` measures it (the border goes on the capsule's radius), so its rows
/// sit inside the border.
#[allow(clippy::too_many_arguments)]
fn grade_single(
    shape: &dyn Shape,
    half: Vector,
    border: f32,
    pose: &Pose,
    feature: Vector,
    out: Vector,
    core_gap: f32,
    offset: Vector,
    prediction: f32,
    w: &mut Worst,
) {
    let fw = *pose * feature;
    let ow = pose.rotation * out;
    let up = if ow.y >= 0.0 { HH } else { -HH };
    let at = Pose::from_translation(offset + fw + ow * core_gap + Vector::Y * up);
    let pose2 = Pose::from_parts(offset + pose.translation, pose.rotation);
    let capsule = Capsule::new_y(HH, R);
    let world = |p: Vector| add(reference(at.rotation, d(p), false), d(at.translation));
    let (wa, wb) = (world(capsule.segment.a), world(capsule.segment.b));
    let (e, n) = exact(&pose2, half, wa, wb);
    let e = e - f64::from(border);
    let Some(c) = crate::query::core_contact(&at, &capsule, &pose2, shape, prediction) else {
        w.missed += 1;
        return;
    };
    w.cases += 1;
    w.dist = w.dist.max((f64::from(c.dist) - e).abs());
    let deg = f64::from(c.normal2.normalize_or_zero().dot(f(n)).clamp(-1.0, 1.0))
        .acos()
        .to_degrees();
    w.deg = w.deg.max(deg);
}

/// The shapes: cuboids of 1 m, 10 m slabs and 100 m, hulls of 1 m and the 10 m cap, and the
/// round forms of the 1 m cuboid and hull with a 5 cm border. Each with its inner box's half
/// extents and its border.
fn shapes() -> Vec<(String, Box<dyn Shape>, Vector, f32)> {
    let mut out: Vec<(String, Box<dyn Shape>, Vector, f32)> = Vec::new();
    for half in [
        Vector::splat(0.5),
        Vector::new(5.0, 0.5, 5.0),
        Vector::new(50.0, 20.0, 50.0),
    ] {
        out.push((
            format!("cuboid {:?}", half.to_array()),
            Box::new(Cuboid::new(half)),
            half,
            0.0,
        ));
    }
    for half in [Vector::splat(0.5), Vector::splat(5.0)] {
        let hull = ConvexPolyhedron::from_convex_hull(&box_points(half)).unwrap();
        out.push((
            format!("hull {:?}", half.to_array()),
            Box::new(hull),
            half,
            0.0,
        ));
    }
    let half = Vector::splat(0.45);
    out.push((
        "round cuboid 0.45 + 0.05".into(),
        Box::new(RoundShape {
            inner_shape: Cuboid::new(half),
            border_radius: 0.05,
        }),
        half,
        0.05,
    ));
    out.push((
        "round hull 0.45 + 0.05".into(),
        Box::new(RoundShape {
            inner_shape: ConvexPolyhedron::from_convex_hull(&box_points(half)).unwrap(),
            border_radius: 0.05,
        }),
        half,
        0.05,
    ));
    out
}

/// One row per shape and placement (face, edge, corner): the worst over the tilts, yaws and
/// seeded rotations, every core gap, both offsets and both predictions (the rows' 0.1 m, and
/// 0.5 m: the mover's probe and step-up query with up to `snap_down + skin`, E4(e) of
/// `reviews/phys30-plan-review.md`). Then the upright capsule beside a vertical edge
/// ([`vertical_edge_rows`]) and a lone triangle ([`triangle_rows`]).
fn rows() -> Vec<(String, Worst)> {
    let mut rows = box_rows(&CORE_GAPS, &OFFSETS);
    rows.extend(vertical_edge_rows(&CORE_GAPS, &OFFSETS));
    rows.extend(triangle_rows(&CORE_GAPS, &OFFSETS));
    rows
}

const PREDICTIONS: [f32; 2] = [PREDICTION, 0.5];

/// Tilts 0 to 90° by 30°, 24 yaws each, and 16 seeded rotations.
fn rotations() -> Vec<Rotation> {
    let mut rotations = Vec::new();
    for tilt in [0.0f32, 30.0, 60.0, 90.0] {
        for k in 0..24 {
            let yaw = Rotation::from_rotation_y(k as f32 * std::f32::consts::TAU / 24.0);
            rotations.push(yaw * Rotation::from_rotation_z(-tilt.to_radians()));
        }
    }
    rotations.extend(seeded_rotations(16));
    rotations
}

const OFFSETS: [Vector; 2] = [Vector::ZERO, Vector::new(400.0, 0.0, -300.0)];

pub(super) fn box_rows(gaps: &[f32], offsets: &[Vector]) -> Vec<(String, Worst)> {
    let rotations = rotations();
    let mut rows = Vec::new();
    for (label, shape, half, border) in shapes() {
        let placements = [
            (
                "face",
                Vector::new(0.37 * half.x, half.y, -0.81 * half.z),
                Vector::Y,
            ),
            (
                "edge",
                Vector::new(half.x, half.y, 0.37 * half.z),
                Vector::new(1.0, 1.0, 0.0).normalize(),
            ),
            ("corner", half, Vector::new(1.0, 1.0, 1.0).normalize()),
        ];
        for (place, feature, out) in placements {
            let mut w = Worst::default();
            for &offset in offsets {
                for rot in &rotations {
                    let pose = Pose::from_parts(Vector::new(0.0, -half.y, 0.0), *rot);
                    for &gap in gaps {
                        for prediction in PREDICTIONS {
                            grade_single(
                                &*shape, half, border, &pose, feature, out, gap, offset,
                                prediction, &mut w,
                            );
                        }
                    }
                }
            }
            rows.push((format!("{label}, {place}"), w));
        }
    }
    rows
}

/// E5's upright capsule beside a vertical edge, its segment parallel to the edge (a building's
/// outside corner, and GJK's degenerate case): boxes and hulls 4 m tall, yawed only, so the
/// edge stays vertical, the core level with the edge's middle and `core_gap` off it
/// horizontally.
pub(super) fn vertical_edge_rows(gaps: &[f32], offsets: &[Vector]) -> Vec<(String, Worst)> {
    let mut rows = Vec::new();
    for (label, shape, half, border) in shapes() {
        let half_y = 2.0;
        let tall = Vector::new(half.x, half_y, half.z);
        let shape: Box<dyn Shape> = if label.starts_with("cuboid") {
            Box::new(Cuboid::new(tall))
        } else if label.starts_with("hull") {
            Box::new(ConvexPolyhedron::from_convex_hull(&box_points(tall)).unwrap())
        } else if label.starts_with("round cuboid") {
            Box::new(RoundShape {
                inner_shape: Cuboid::new(tall),
                border_radius: border,
            })
        } else if label.starts_with("round hull") {
            Box::new(RoundShape {
                inner_shape: ConvexPolyhedron::from_convex_hull(&box_points(tall)).unwrap(),
                border_radius: border,
            })
        } else {
            unreachable!("{label}: {shape:?}", shape = shape.shape_type())
        };
        let mut w = Worst::default();
        for &offset in offsets {
            for k in 0..24 {
                let rot = Rotation::from_rotation_y(k as f32 * std::f32::consts::TAU / 24.0);
                let pose = Pose::from_parts(Vector::ZERO, rot);
                // The core runs up from `HH` below the edge's middle to `HH` above it.
                let feature = Vector::new(tall.x, -HH, tall.z);
                let out = Vector::new(1.0, 0.0, 1.0).normalize();
                for &gap in gaps {
                    for prediction in PREDICTIONS {
                        grade_single(
                            &*shape, tall, border, &pose, feature, out, gap, offset, prediction,
                            &mut w,
                        );
                    }
                }
            }
        }
        rows.push((format!("{label} 4 m tall, vertical edge"), w));
    }
    rows
}

/// A lone triangle (E5; `core_contact`'s general path, which no engine shape takes but which
/// PHYS-30 changed): its face, an edge and a corner, the core `core_gap` off along a direction
/// in the feature's normal cone, graded against `segment_triangle` in `f64`.
pub(super) fn triangle_rows(gaps: &[f32], offsets: &[Vector]) -> Vec<(String, Worst)> {
    let tri = [
        Vector::new(-1.0, 0.0, -1.0),
        Vector::new(1.5, 0.0, -0.8),
        Vector::new(-0.6, 0.0, 1.2),
    ];
    let shape = Triangle::new(tri[0], tri[1], tri[2]);
    let edge = tri[1] - tri[0];
    let perp = Vector::new(edge.z, 0.0, -edge.x).normalize();
    let perp = if perp.dot(tri[2] - tri[0]) > 0.0 {
        -perp
    } else {
        perp
    };
    let inward = (tri[1] - tri[0]).normalize() + (tri[2] - tri[0]).normalize();
    let placements = [
        ("face", (tri[0] + tri[1] + tri[2]) / 3.0, Vector::Y),
        (
            "edge",
            (tri[0] + tri[1]) * 0.5,
            (perp + Vector::Y).normalize(),
        ),
        (
            "corner",
            tri[0],
            (Vector::Y - inward.normalize()).normalize(),
        ),
    ];
    let rotations = rotations();
    let mut rows = Vec::new();
    for (place, feature, out) in placements {
        let mut w = Worst::default();
        for &offset in offsets {
            for rot in &rotations {
                let pose2 = Pose::from_parts(offset, *rot);
                let fw = pose2 * feature;
                let ow = rot * out;
                let up = if ow.y >= 0.0 { HH } else { -HH };
                let world_tri = tri.map(|v| add(reference(*rot, d(v), false), d(offset)));
                for &gap in gaps {
                    let at = Pose::from_translation(fw + ow * gap + Vector::Y * up);
                    let capsule = Capsule::new_y(HH, R);
                    let world =
                        |p: Vector| add(reference(at.rotation, d(p), false), d(at.translation));
                    let (wa, wb) = (world(capsule.segment.a), world(capsule.segment.b));
                    let (e, p, q) = segment_triangle(wa, wb, world_tri);
                    let n = scaled(sub(p, q), 1.0 / e);
                    for prediction in PREDICTIONS {
                        let Some(c) =
                            crate::query::core_contact(&at, &capsule, &pose2, &shape, prediction)
                        else {
                            w.missed += 1;
                            continue;
                        };
                        w.cases += 1;
                        w.dist = w.dist.max((f64::from(c.dist) - (e - f64::from(R))).abs());
                        let deg =
                            f64::from(c.normal2.normalize_or_zero().dot(f(n)).clamp(-1.0, 1.0))
                                .acos()
                                .to_degrees();
                        w.deg = w.deg.max(deg);
                    }
                }
            }
        }
        rows.push((format!("lone triangle, {place}"), w));
    }
    rows
}

pub(super) fn failures(rows: &[(String, Worst)]) -> Vec<String> {
    rows.iter()
        .filter(|(label, w)| {
            // E5's bars: 0.1° everywhere; 2e-7 m on boxes and hulls (PR 1's), 5e-7 m on the
            // lone triangle, whose general path is graded at 2e-7 m with 1.97e-7 m measured.
            let bar = if label.starts_with("lone triangle") {
                5e-7
            } else {
                2e-7
            };
            w.cases == 0 || w.missed > 0 || w.deg > 0.1 || w.dist > bar
        })
        .map(|(label, w)| {
            format!(
                "{label}: {} cases, {} missed, {:.3}°, {:.2e} m",
                w.cases, w.missed, w.deg, w.dist
            )
        })
        .collect()
}

#[test]
fn a_single_shape_is_exact_at_its_edges_and_corners_down_to_the_exact_gap() {
    let failed = failures(&rows());
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The same rows with the handover put back at `CORE_HANDOVER`: the edge and corner rows miss
/// PR 1's bars (the gaps under 1 cm take the whole capsule's query), so the rows above test
/// PHYS-30's change.
#[cfg(feature = "test-faults")]
#[test]
fn with_the_handover_at_one_centimetre_the_edge_and_corner_rows_miss() {
    let was = crate::faults::set_exact_handover_off(true);
    let rows = rows();
    crate::faults::set_exact_handover_off(was);
    let failed = failures(&rows);
    assert!(
        failed.iter().any(|f| f.contains("edge")) && failed.iter().any(|f| f.contains("corner")),
        "{failed:#?}"
    );
}

#[test]
#[ignore = "a measurement: cargo test -p euc_physics --features test-faults --lib phys30_rows_table -- --ignored --nocapture"]
fn phys30_rows_table() {
    #[cfg(feature = "test-faults")]
    let runs = [false, true];
    #[cfg(not(feature = "test-faults"))]
    let runs = [false];
    for old in runs {
        #[cfg(feature = "test-faults")]
        let was = crate::faults::set_exact_handover_off(old);
        println!(
            "handover at {}:",
            if old {
                "CORE_HANDOVER (phys30 off)"
            } else {
                "CORE_EXACT_GAP"
            }
        );
        println!("| row | cases | missed | worst |dist error| (m) | worst normal (deg) |");
        println!("|---|---|---|---|---|");
        for (label, w) in rows() {
            println!(
                "| {label} | {} | {} | {:.2e} | {:.3} |",
                w.cases, w.missed, w.dist, w.deg
            );
        }
        #[cfg(feature = "test-faults")]
        crate::faults::set_exact_handover_off(was);
    }
}
