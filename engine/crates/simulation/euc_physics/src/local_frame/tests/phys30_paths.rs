//! PHYS-30's path and confinement tests (E3 and E8 of `reviews/phys30-plan-review.md`): which
//! side of the threshold answered a single shape's query, read from the `test-faults` handover
//! counter, and that the `phys30` switch changes nothing outside the band it moves,
//! `[CORE_EXACT_GAP, CORE_HANDOVER)`.

use super::*;
use crate::query::{CORE_EXACT_GAP, CORE_HANDOVER};
use rapier3d::parry::shape::{ConvexPolyhedron, RoundShape, Shape, Triangle};

/// A shape, and its placements: the feature (shape-local, on a round shape's inner shape) and a
/// direction in the feature's normal cone.
struct Case {
    label: String,
    shape: Box<dyn Shape>,
    places: Vec<(&'static str, Vector, Vector)>,
    /// Whether a negative core gap means the core is inside (not for a triangle).
    solid: bool,
}

fn box_places(half: Vector) -> Vec<(&'static str, Vector, Vector)> {
    vec![
        (
            "face",
            Vector::new(0.37 * half.x, half.y, -0.41 * half.z),
            Vector::Y,
        ),
        (
            "edge",
            Vector::new(half.x, half.y, 0.37 * half.z),
            Vector::new(1.0, 1.0, 0.0).normalize(),
        ),
        ("corner", half, Vector::new(1.0, 1.0, 1.0).normalize()),
    ]
}

fn hull(half: Vector) -> ConvexPolyhedron {
    ConvexPolyhedron::from_convex_hull(&box_points(half)).unwrap()
}

/// E3's set: cuboids of 0.5 m, 10 m and 1 km, hulls of 2 m and the 10 m cap, both round forms
/// and a lone triangle.
fn cases(sizes: bool) -> Vec<Case> {
    let mut out = Vec::new();
    let cuboids: &[f32] = if sizes { &[0.25, 5.0, 500.0] } else { &[0.5] };
    for &h in cuboids {
        let half = Vector::splat(h);
        out.push(Case {
            label: format!("cuboid {}", 2.0 * h),
            shape: Box::new(Cuboid::new(half)),
            places: box_places(half),
            solid: true,
        });
    }
    let hulls: &[f32] = if sizes { &[1.0, 5.0] } else { &[0.5] };
    for &h in hulls {
        let half = Vector::splat(h);
        out.push(Case {
            label: format!("hull {}", 2.0 * h),
            shape: Box::new(hull(half)),
            places: box_places(half),
            solid: true,
        });
    }
    let half = Vector::splat(0.45);
    out.push(Case {
        label: "round cuboid".into(),
        shape: Box::new(RoundShape {
            inner_shape: Cuboid::new(half),
            border_radius: 0.05,
        }),
        places: box_places(half),
        solid: true,
    });
    out.push(Case {
        label: "round hull".into(),
        shape: Box::new(RoundShape {
            inner_shape: hull(half),
            border_radius: 0.05,
        }),
        places: box_places(half),
        solid: true,
    });
    let tri = [
        Vector::new(-1.0, 0.0, -1.0),
        Vector::new(1.5, 0.0, -0.8),
        Vector::new(-0.6, 0.0, 1.2),
    ];
    let edge = tri[1] - tri[0];
    let perp = Vector::new(edge.z, 0.0, -edge.x).normalize();
    let perp = if perp.dot(tri[2] - tri[0]) > 0.0 {
        -perp
    } else {
        perp
    };
    let inward = (tri[1] - tri[0]).normalize() + (tri[2] - tri[0]).normalize();
    out.push(Case {
        label: "lone triangle".into(),
        shape: Box::new(Triangle::new(tri[0], tri[1], tri[2])),
        places: vec![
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
        ],
        solid: false,
    });
    out
}

/// The capsule whose core's low end is `core_gap` from `feature` along `out`, the core running
/// away from the shape, against the shape at `pose2`. A round shape's core gap is to its inner
/// shape, as `core_contact` measures it.
fn capsule_at(pose2: &Pose, feature: Vector, out: Vector, core_gap: f32) -> Pose {
    let ow = pose2.rotation * out;
    let up = if ow.y >= 0.0 { HH } else { -HH };
    Pose::from_translation(*pose2 * feature + ow * core_gap + Vector::Y * up)
}

/// E8's path test: at a core gap of 0.99 `CORE_EXACT_GAP` a single shape hands over to the
/// whole capsule's query (the counter rises by exactly one), and at 1.01 it stays on the core
/// (it does not rise); with `phys30` off it hands over at both. Per shape, at a face and an
/// edge, so a threshold of 1e-3, a threshold left at 1e-2, or any one of the three sites (the
/// cuboid's, the hull's, the general path's) left at 1e-2 fails here.
#[test]
fn the_handover_is_at_the_exact_gap() {
    let capsule = Capsule::new_y(HH, R);
    let mut rotations = vec![Rotation::IDENTITY];
    rotations.extend(seeded_rotations(4));
    let mut failed = Vec::new();
    for old in [false, true] {
        let was = crate::faults::set_exact_handover_off(old);
        for case in cases(false) {
            for &(place, feature, out) in case.places.iter().filter(|p| p.0 != "corner") {
                for rot in &rotations {
                    let pose2 = Pose::from_parts(Vector::ZERO, *rot);
                    for (k, want_old, want_new) in [(0.99f32, 1, 1), (1.01, 1, 0)] {
                        let at = capsule_at(&pose2, feature, out, k * CORE_EXACT_GAP);
                        let before = crate::faults::handovers();
                        let c = crate::query::core_contact(
                            &at,
                            &capsule,
                            &pose2,
                            &*case.shape,
                            PREDICTION,
                        );
                        let n = crate::faults::handovers() - before;
                        let want = if old { want_old } else { want_new };
                        if c.is_none() || n != want {
                            failed.push(format!(
                                "{} {place} at {k} ε, phys30 {}: {n} handovers, want {want}",
                                case.label,
                                if old { "off" } else { "on" }
                            ));
                        }
                    }
                }
            }
        }
        crate::faults::set_exact_handover_off(was);
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// E3's confinement test: over a seeded sweep (E3's shapes, faces, edges and corners, core gaps
/// from −r/2 to past the resting gap, tilts and yaws, offsets 0 and 500 m, predictions 0.1 and
/// 0.5 m), every query with `phys30` off is bit for bit the query with it on, except where the
/// core gap is in `[CORE_EXACT_GAP, CORE_HANDOVER)`. The sweep's gaps keep at least 1 mm from the
/// band's ends, far above the placement's rounding 500 m out (about 3e-5 m). The band's own
/// rows must differ somewhere, so the switch is shown to act.
#[test]
fn with_phys30_off_every_query_is_mains_bit_for_bit() {
    let capsule = Capsule::new_y(HH, R);
    let gaps = [
        -R / 2.0,
        -0.05,
        -1e-3,
        0.0,
        5e-4,
        1e-3,
        2e-3,
        4e-3,
        6e-3,
        9e-3,
        1.1e-2,
        2e-2,
        0.1,
        R + SKIN,
        R + PREDICTION - 1e-2,
    ];
    let mut rotations = Vec::new();
    for tilt in [0.0f32, 30.0, 60.0] {
        for k in 0..8 {
            let yaw = Rotation::from_rotation_y(k as f32 * std::f32::consts::TAU / 8.0 + 0.1);
            rotations.push(yaw * Rotation::from_rotation_z(-tilt.to_radians()));
        }
    }
    rotations.extend(seeded_rotations(8));
    // PHYS-30's confinement, with PHYS-31's band off: below `CORE_EXACT_GAP` the band answers
    // whatever `phys30` says (`phys31_paths` confines the band itself).
    let _band = crate::faults::band_off_guard();
    let (mut same, mut moved, mut outside) = (0u32, 0u32, Vec::new());
    for case in cases(true) {
        for &(place, feature, out) in &case.places {
            for offset in [Vector::ZERO, Vector::new(400.0, 0.0, -300.0)] {
                for rot in &rotations {
                    let pose2 = Pose::from_parts(offset, *rot);
                    for gap in gaps {
                        if gap < 0.0 && !case.solid {
                            continue;
                        }
                        let at = capsule_at(&pose2, feature, out, gap);
                        for prediction in [PREDICTION, 0.5] {
                            let query = |old: bool| {
                                let was = crate::faults::set_exact_handover_off(old);
                                let c = crate::query::core_contact(
                                    &at,
                                    &capsule,
                                    &pose2,
                                    &*case.shape,
                                    prediction,
                                );
                                crate::faults::set_exact_handover_off(was);
                                bits(c)
                            };
                            if query(false) == query(true) {
                                same += 1;
                            } else if (CORE_EXACT_GAP..CORE_HANDOVER).contains(&gap) {
                                moved += 1;
                            } else {
                                outside.push(format!("{} {place} at {gap}", case.label));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(outside.is_empty(), "{outside:#?}");
    assert!(
        moved > 100 && same > 10_000,
        "{moved} moved, {same} the same"
    );
}
